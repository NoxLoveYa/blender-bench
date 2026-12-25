//! The threads: one draws and tells, a few load. They share one list of what is wanted, which every ask replaces.

use std::collections::{HashMap, HashSet};
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
};

use crate::camera::Camera;
use crate::draw::{Ask, Renderer};
use crate::error::{Error, Problem, Result, broken};
use crate::gpu::Gpu;
use crate::load::{self, Limits, Model};

/// What all models may take on the graphics card. Those shown share it equally; the others stay while there is room.
const BUDGET: usize = 2 << 30;
const LOADERS: usize = 3;
const LONGEST_SIDE: u32 = 4096;
/// Pixels that are drawn and fetched at once.
const BATCH: u32 = 32 << 20;
/// After so long without a picture, the memory that only drawing needs is let go.
const REST: Duration = Duration::from_secs(5);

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
}

/// A finished picture.
#[derive(Clone, Debug)]
pub struct Drawn {
    pub id: u64,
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
}

struct Wanted {
    view: View,
    /// Its picture is not drawn yet.
    due: bool,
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
}

struct Loading {
    stop: Arc<AtomicBool>,
    /// The file is open.
    reading: bool,
}

impl Viewer {
    /// `tell` gets every event, on the one thread that draws: hand the pictures over and return soon.
    pub fn start(tell: impl FnMut(Event) + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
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
                let due = old
                    .remove(&view.id)
                    .is_none_or(|old| old.due || old.view != view);
                Wanted { view, due }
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

impl State {
    fn bytes(&self) -> usize {
        self.models
            .values()
            .filter_map(|entry| entry.model.as_ref())
            .map(|model| model.bytes)
            .sum()
    }

    /// Brings the models in line with the views.
    fn tidy(&mut self) {
        for wanted in &self.views {
            if !self.models.contains_key(&wanted.view.model) {
                self.models
                    .insert(wanted.view.model.clone(), Entry::default());
            }
        }
        let shown: HashSet<&Path> = self.views.iter().map(|w| &*w.view.model).collect();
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
            if self.bytes() <= BUDGET && !self.over {
                break;
            }
            if let Some(entry) = self.models.get_mut(&path) {
                entry.model = None;
            }
        }
    }

    /// The next model to load, those of the first views first, and for what.
    fn next(&self) -> Option<(PathBuf, Limits)> {
        let shown: HashSet<&Path> = self.views.iter().map(|w| &*w.view.model).collect();
        let share = BUDGET / shown.len().max(1);
        let crowded = self.bytes() > BUDGET;
        let find = |again: bool| {
            self.views.iter().find_map(|wanted| {
                let path = &wanted.view.model;
                let entry = self.models.get(path)?;
                if entry.failed || entry.loading.is_some() || entry.model.is_some() != again {
                    return None;
                }
                let limits = Limits {
                    cap: self.cap(path),
                    share,
                };
                (!again || entry.unfit(limits, crowded)).then(|| (path.clone(), limits))
            })
        };
        // What shows nothing yet comes before what could be sharper.
        find(false).or_else(|| find(true))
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
            .map(|(view, model)| Ask {
                model,
                camera: view.camera,
                width: view.width,
                height: view.height,
                pitches: &view.pitches,
            })
            .collect();
        let pictures = renderer.draw(&asks)?;
        drop(asks);
        for ((view, _), pixels) in batch.into_iter().zip(pictures) {
            // Its viewport may have changed meanwhile. An older camera is still good: it is a step of the drag.
            let fits = shared.lock().views.iter().any(|wanted| {
                let now = &wanted.view;
                (now.id, &now.model, now.width, now.height)
                    == (view.id, &view.model, view.width, view.height)
            });
            if fits {
                tell(Event::Drawn(Drawn {
                    id: view.id,
                    width: view.width,
                    height: view.height,
                    camera: view.camera,
                    pixels,
                }));
            }
        }
    }
}

type Work = (Vec<(PathBuf, Error)>, Vec<(View, Arc<Model>)>);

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
        let State { views, models, .. } = &mut *state;
        let mut batch = Vec::new();
        let mut pixels = 0;
        for wanted in views.iter_mut().filter(|wanted| wanted.due) {
            let Some(model) = models
                .get(&wanted.view.model)
                .and_then(|entry| entry.model.clone())
            else {
                continue;
            };
            pixels += wanted.view.width * wanted.view.height;
            if pixels > BATCH && !batch.is_empty() {
                break;
            }
            wanted.due = false;
            batch.push((wanted.view.clone(), model));
        }
        if !failures.is_empty() || !batch.is_empty() {
            return Ok(Some((failures, batch)));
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
fn load(shared: &Shared, gpu: &Gpu) {
    // SAFETY: the handle of the own thread is always valid. If it fails, the thread is as urgent as others.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    let mut state = shared.lock();
    while !state.over {
        let Some((path, limits)) = state.next() else {
            state = shared.load.wait(state).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(entry) = state.models.get_mut(&path) {
            entry.loading = Some(Loading {
                stop: stop.clone(),
                reading: true,
            });
        }
        drop(state);

        let stopped = || stop.load(Ordering::Relaxed);
        let bytes = guarded(|| load::read(&path, &stopped), Problem::Unreadable);
        shared.lock().closed(&path, &stop);
        shared.closed.notify_all();
        let result = bytes.and_then(|bytes| {
            if stopped() {
                return Err(broken("cancelled"));
            }
            guarded(
                || load::load(gpu, &bytes, limits, &stopped),
                Problem::Broken,
            )
        });

        state = shared.lock();
        state.loaded(&path, limits, &stop, result);
        shared.draw.notify_one();
        // It may have made another model unfit.
        shared.load.notify_all();
    }
}

impl State {
    /// The entry of a load, unless it was forgotten meanwhile.
    fn entry(&mut self, path: &Path, stop: &Arc<AtomicBool>) -> Option<&mut Entry> {
        self.models.get_mut(path).filter(|entry| {
            let loading = entry.loading.as_ref();
            loading.is_some_and(|l| Arc::ptr_eq(&l.stop, stop))
        })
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
                    wanted.due |= wanted.view.model == path;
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
