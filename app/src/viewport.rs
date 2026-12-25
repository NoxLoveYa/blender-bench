//! Models in 3D, for any screen. A screen puts `Viewport`s with slots 0, 1, 2… into its `.slint` file and says with
//! `show` which run stands in which slot; the rest is done here. Each run has a camera of its own while its benchmark
//! is open; where several show, the user can have their angle turn together. Until a model is drawn, and for good when
//! it cannot be, its flat picture from nearest to its camera stands at the same place.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bench::{Experiment, Run, Snapshot, State as RunState, View as Angle};
use slint::{ComponentHandle as _, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};
use viewer::MORPH;
pub use viewer::{Camera, Drawn, Error, Event, Outline, Problem, View, Viewer};

use crate::App;
use crate::jobs::Post;
use crate::pictures::{Shown, Want};
use crate::screens::turn::{self, FRAMES};
use crate::screens::update;
use crate::ui::{Arranged, Choice, MenuRow, ModelView, RankView, Viewports};
use crate::words;

/// What draws the models: `Viewer`, or what stands in for it in a test.
pub trait Engine: Send + Sync {
    fn show(&self, views: Vec<View>);
    /// May wait for a file that is being read.
    fn forget(&self, path: &Path);
}

impl Engine for Viewer {
    fn show(&self, views: Vec<View>) {
        Viewer::show(self, views);
    }

    fn forget(&self, path: &Path) {
        Viewer::forget(self, path);
    }
}

pub type Tell = Box<dyn FnMut(Event) + Send>;
type Start = Box<dyn Fn(Tell) -> Arc<dyn Engine>>;

/// The flat pictures are not sharper than that, or need not be.
const FLAT: u32 = 1024;
/// Degrees for one press of a key.
const KEY_TURN: f32 = 15.0;
const KEY_ZOOM: f32 = 1.2;
/// Of the filling size, so that the model does not get lost.
const LEAST_ZOOM: f32 = 0.4;
/// Where the camera starts, unless the case has an angle about there.
const CORNER: (f32, f32) = (35.0, 25.0);
/// The angles one click away, after the one of the start.
const ANGLES: [(&str, f32, f32); 4] = [
    ("Front", 0.0, 0.0),
    ("Left", 90.0, 0.0),
    ("Back", 180.0, 0.0),
    ("Top", 0.0, 90.0),
];

/// Of the width of a tile to its height, for the choice of how many stand side by side: a wide one shows no more of
/// the model.
const WIDE: f32 = 1.25;

/// Whose viewports are on the screen, and how they stand there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrangement {
    Rank(RankView),
    Compare,
    /// `large`: one build alone.
    Live {
        large: bool,
    },
}

impl Arrangement {
    /// What its viewports say they are written for. `None`: it has none.
    fn written(self) -> Option<Arranged> {
        Some(match self {
            Self::Rank(RankView::One) => Arranged::RankOne,
            Self::Rank(RankView::Two) => Arranged::RankTwo,
            Self::Rank(RankView::Overview) => Arranged::RankOverview,
            Self::Rank(RankView::Versions) => return None,
            Self::Compare => Arranged::Compare,
            Self::Live { large: false } => Arranged::LiveTiles,
            Self::Live { large: true } => Arranged::LiveLarge,
        })
    }

    /// Several results to compare, which the user may turn together.
    fn may_turn_together(self) -> bool {
        matches!(
            self,
            Self::Compare | Self::Rank(RankView::Two | RankView::Overview)
        )
    }
}

/// Where a result is looked at from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    yaw: f32,
    pitch: f32,
    /// 1: the model fills the viewport.
    zoom: f32,
    /// Where the middle of the model is, from the middle of the viewport: see `Camera::with_middle`. In the picture, so
    /// that a turn leaves it there.
    middle: (f32, f32),
}

impl Look {
    fn at((yaw, pitch): (f32, f32)) -> Self {
        Self {
            yaw,
            pitch,
            zoom: 1.0,
            middle: (0.0, 0.0),
        }
    }

    fn angle(self) -> (f32, f32) {
        (self.yaw, self.pitch)
    }

    /// From this angle, with its own zoom and place.
    fn turned_to(self, (yaw, pitch): (f32, f32)) -> Self {
        Self { yaw, pitch, ..self }
    }

    /// Closer or farther by a key, about the middle of the viewport: `Camera::zoom` there does the same.
    fn zoomed(self, by: f32) -> Self {
        let zoom = (self.zoom * by).clamp(LEAST_ZOOM, 30.0);
        let by = zoom / self.zoom;
        let middle = (self.middle.0 * by, self.middle.1 * by);
        Self {
            zoom,
            middle: back(self, zoom).unwrap_or(middle),
            ..self
        }
    }
}

/// Where the middle of the model is after zooming out to `zoom`: on its way back, and there when the model fills the
/// viewport. `None`: it did not zoom out.
fn back(from: Look, zoom: f32) -> Option<(f32, f32)> {
    (zoom < from.zoom).then(|| {
        if zoom <= 1.0 {
            return (0.0, 0.0);
        }
        let left = (zoom - 1.0) / (from.zoom - 1.0);
        (from.middle.0 * left, from.middle.1 * left)
    })
}

impl Default for Look {
    fn default() -> Self {
        Self::at(CORNER)
    }
}

/// The pictures that came since the UI thread last looked, by the ids of their views.
#[derive(Default)]
struct Fresh {
    pictures: HashMap<u64, (PathBuf, SharedPixelBuffer<Rgb8Pixel>)>,
    /// The UI thread is on its way.
    told: bool,
}

/// A copy of what a build at work has written so far, and the outline of that model.
pub type SoFar = (Arc<Snapshot>, Outline);

/// What a viewport shows of a build at work, and what takes its place.
struct Version {
    /// The copy that stands for the model; `None`: that of the build, which is over, does.
    copy: Option<SoFar>,
    /// The last one that was drawn, until the one in its place is: that may still turn out broken.
    before: Option<SoFar>,
    /// The build is over, and its model is this copy, byte for byte.
    is_final: bool,
}

/// A slot and what stands in it.
struct Slot {
    run: Run,
    /// Another one for each run that comes into the slot.
    id: u64,
    drawn: Option<(Image, (u32, u32))>,
    flat: Option<Shown>,
}

#[derive(Default)]
pub struct State {
    start: RefCell<Option<Start>>,
    engine: RefCell<Option<Arc<dyn Engine>>>,
    lost: Cell<bool>,
    /// By the folder of the run, while its benchmark is open. Not in it: from where the camera starts.
    looks: RefCell<HashMap<PathBuf, Look>>,
    /// The folder of the run whose model was touched last.
    touched: RefCell<Option<PathBuf>>,
    /// The user turns several together, and the angle they all have while they do.
    together: Cell<bool>,
    common: Cell<Option<(f32, f32)>>,
    /// The angle of the case whose flat pictures show in place of the models, until these are turned.
    picture: Cell<Option<usize>>,
    /// Where it starts.
    first: Cell<Look>,
    angles: RefCell<Vec<Angle>>,
    /// In pixels, by slot. 0: out of sight.
    sizes: RefCell<HashMap<usize, (u32, u32)>>,
    slots: RefCell<Vec<Slot>>,
    /// `None`: no screen with viewports is open.
    arranged: Cell<Option<Arrangement>>,
    /// The last one was the page of a benchmark at work, also while no viewports show since.
    was_live: Cell<bool>,
    /// Those that come next: their models are loaded already.
    ahead: RefCell<Vec<Run>>,
    /// By the folder of the run: its model, or that it has none. Not in it: not asked for yet.
    models: RefCell<HashMap<PathBuf, Option<PathBuf>>>,
    /// By the folder of the run, of those with a model that could be measured.
    outlines: RefCell<HashMap<PathBuf, Outline>>,
    asked: RefCell<HashSet<PathBuf>>,
    /// Set, and another one taken, when what is being read of the models is of no use any more.
    unneeded: RefCell<Arc<AtomicBool>>,
    /// By the folder of the run, of those whose build was at work: see `Version`.
    so_far: RefCell<HashMap<PathBuf, Version>>,
    /// The models that cannot be shown.
    stuck: RefCell<HashSet<PathBuf>>,
    ids: Cell<u64>,
    fresh: Arc<Mutex<Fresh>>,
    rows: Rc<VecModel<ModelView>>,
    /// The angles as a menu.
    angle_rows: Rc<VecModel<MenuRow>>,
}

impl State {
    /// For work off the UI thread: `forget` may wait.
    pub fn engine(&self) -> Option<Arc<dyn Engine>> {
        self.engine.borrow().clone()
    }

    /// How models are drawn. Without it only flat pictures show.
    pub fn draw_with(&self, start: impl Fn(Tell) -> Arc<dyn Engine> + 'static) {
        self.start.replace(Some(Box::new(start)));
        self.lost.set(false);
    }

    fn size(&self, slot: usize) -> (u32, u32) {
        self.sizes.borrow().get(&slot).copied().unwrap_or_default()
    }

    fn pitches(&self) -> Vec<f32> {
        self.angles.borrow().iter().map(|v| v.pitch).collect()
    }

    /// From where this run is looked at.
    fn look(&self, run: &Path) -> Look {
        let looks = self.looks.borrow();
        looks.get(run).copied().unwrap_or(self.first.get())
    }

    /// Every camera is back at the start.
    fn start_over(&self) {
        self.looks.borrow_mut().clear();
        self.touched.take();
        self.common.take();
    }

    /// Looks at all that show from this angle of the case. False: it has no such angle.
    fn see_from(&self, angle: usize) -> bool {
        let place = self.angles.borrow().get(angle).map(|v| (v.yaw, v.pitch));
        let Some(place) = place else { return false };
        let look = Look::at(place);
        let shown = self.runs().into_iter().map(|run| (run, look));
        self.looks.borrow_mut().extend(shown);
        self.common.set(Some(look.angle()));
        true
    }

    /// The folders of the runs in the slots.
    fn runs(&self) -> Vec<PathBuf> {
        let slots = self.slots.borrow();
        slots.iter().map(|slot| slot.run.dir.clone()).collect()
    }

    /// The slot of the model that was touched last, if it is there.
    fn touched(&self) -> Option<usize> {
        let touched = self.touched.borrow();
        let slots = self.slots.borrow();
        slots
            .iter()
            .position(|slot| Some(&slot.run.dir) == touched.as_ref())
    }

    /// From where the one that is meant where several show is looked at: that touched last, or else the first.
    fn meant_look(&self) -> Look {
        let slots = self.slots.borrow();
        let meant = slots.get(self.touched().unwrap_or(0));
        meant.map_or(self.first.get(), |slot| self.look(&slot.run.dir))
    }

    fn is_together(&self) -> bool {
        let arranged = self.arranged.get();
        self.together.get() && arranged.is_some_and(Arrangement::may_turn_together)
    }

    /// While they turn together, all that show have the angle of the one touched last; if that does not show, the one
    /// they had.
    fn join(&self) {
        if !self.is_together() {
            return;
        }
        let runs = self.runs();
        let touched = self.touched().map(|slot| self.look(&runs[slot]).angle());
        let angle = touched
            .or(self.common.get())
            .unwrap_or_else(|| self.meant_look().angle());
        self.common.set(Some(angle));
        for run in runs {
            let look = self.look(&run).turned_to(angle);
            self.looks.borrow_mut().insert(run, look);
        }
    }

    /// What shows the whole of this one from there.
    fn filling(&self, look: Look, run: &Run, size: (u32, u32)) -> Camera {
        let instead = self.instead(&run.dir).map(|copy| copy.1);
        let outline = instead.or_else(|| self.outlines.borrow().get(&run.dir).copied());
        let outline = outline.unwrap_or_else(|| {
            let checks = run.outcome.checks.as_ref();
            Outline::of_box(checks.map_or([0.0; 3], |c| c.size))
        });
        Camera::filling(&outline, &self.pitches(), (look.yaw, look.pitch), size)
    }

    fn camera(&self, look: Look, run: &Run, size: (u32, u32)) -> Camera {
        let fills = self.filling(look, run, size);
        let zoom = look.zoom * fills.zoom;
        Camera { zoom, ..fills }.with_middle(look.middle)
    }

    /// Whether it is known how large this one is to be shown: a picture before that would jump.
    fn is_measured(&self, run: &Run) -> bool {
        self.lost.get() || self.models.borrow().contains_key(&run.dir)
    }

    /// The model of this run, or what stands in for it, if there is one that can be shown.
    fn model(&self, run: &Run) -> Option<PathBuf> {
        if self.lost.get() {
            return None;
        }
        if let Some(copy) = self.instead(&run.dir) {
            return Some(copy.0.path().into());
        }
        let model = self.models.borrow().get(&run.dir).cloned().flatten()?;
        (!self.stuck.borrow().contains(&model)).then_some(model)
    }

    /// Whether the model of this run cannot be shown.
    fn is_stuck(&self, run: &Path) -> bool {
        let models = self.models.borrow();
        let model = models.get(run).and_then(Option::as_ref);
        model.is_some_and(|m| self.stuck.borrow().contains(m))
    }

    /// The model of a finished build cannot be shown, or it has none, and this copy from its time at work stays in its
    /// place until there are flat pictures. Only the page of a benchmark at work has copies.
    fn instead(&self, run: &Path) -> Option<SoFar> {
        let has_none = matches!(self.models.borrow().get(run), Some(None));
        if !has_none && !self.is_stuck(run) {
            return None;
        }
        let so_far = self.so_far.borrow();
        let version = so_far.get(run).filter(|v| v.copy.is_none())?;
        let stuck = self.stuck.borrow();
        let before = version.before.clone();
        before.filter(|copy| !stuck.contains(copy.0.path()))
    }

    /// Whether the model of this run takes the place of one that its viewport showed, and is not drawn yet.
    fn is_update(&self, run: &Path) -> bool {
        let so_far = self.so_far.borrow();
        let has_before = so_far.get(run).is_some_and(|v| v.before.is_some());
        has_before && self.instead(run).is_none()
    }

    /// The model that takes the place of another is drawn: the one before it is not needed any more.
    fn has_updated(&self, run: &Path) {
        let mut so_far = self.so_far.borrow_mut();
        match so_far.get_mut(run) {
            Some(version) if version.copy.is_some() => version.before = None,
            _ => drop(so_far.remove(run)),
        }
    }

    /// Lets this copy stand for the model of the run. False: it does already, or it cannot be shown.
    fn put(&self, run: &Path, copy: SoFar) -> bool {
        let path = copy.0.path();
        let mut so_far = self.so_far.borrow_mut();
        let now = so_far.get(run).and_then(|v| v.copy.as_ref());
        if now.is_some_and(|now| now.0.path() == path) || self.stuck.borrow().contains(path) {
            return false;
        }
        // The last one that was drawn stays behind this one until this is.
        let before = so_far.remove(run).and_then(|v| v.before.or(v.copy));
        self.models
            .borrow_mut()
            .insert(run.into(), Some(path.into()));
        self.outlines.borrow_mut().insert(run.into(), copy.1);
        let version = Version {
            copy: Some(copy),
            before,
            is_final: false,
        };
        so_far.insert(run.into(), version);
        true
    }

    /// The model of a build that is over, or that it has none: it takes the place of the copy, if there is one.
    fn take_over(&self, run: PathBuf, model: Option<PathBuf>, outline: Option<Outline>) {
        let old = self.so_far.borrow_mut().remove(&run);
        match outline {
            Some(outline) => self.outlines.borrow_mut().insert(run.clone(), outline),
            None => self.outlines.borrow_mut().remove(&run),
        };
        if let Some(before) = old.and_then(|v| v.before.or(v.copy)) {
            let version = Version {
                copy: None,
                before: Some(before),
                is_final: false,
            };
            self.so_far.borrow_mut().insert(run.clone(), version);
        }
        self.models.borrow_mut().insert(run, model);
    }

    /// A copy, or the model of a finished build, that cannot be shown leaves its place to the last copy that could, if
    /// there was one. True: it did.
    fn fall_back(&self, model: &Path) -> bool {
        let run = {
            let (so_far, models) = (self.so_far.borrow(), self.models.borrow());
            let is_it = |run: &&PathBuf| {
                models
                    .get(*run)
                    .is_some_and(|m| m.as_deref() == Some(model))
            };
            so_far.keys().find(is_it).cloned()
        };
        let Some(run) = run else { return false };
        // The build is over: the last copy that was drawn stays in its place, see `instead`.
        if let Some(version) = self.so_far.borrow_mut().get_mut(&run)
            && version.before.is_some()
            && (version.copy.is_none() || version.is_final)
        {
            version.copy = None;
            return true;
        }
        let Some(version) = self.so_far.borrow_mut().remove(&run) else {
            return false;
        };
        match (version.copy, version.before) {
            (Some(_), Some(before)) => self.put(&run, before),
            (Some(_), None) => {
                self.models.borrow_mut().remove(&run);
                self.outlines.borrow_mut().remove(&run);
                self.blank(&run);
                true
            }
            // Nothing stands behind it: as for any other.
            (None, _) => false,
        }
    }

    /// Takes the drawn picture of this run out of its viewport.
    fn blank(&self, run: &Path) {
        for slot in self.slots.borrow_mut().iter_mut() {
            if slot.run.dir == run {
                slot.drawn = None;
            }
        }
    }

    /// What is being read of the models is of no use any more: it does not hold up what is asked next.
    fn stop_reading(&self) {
        self.unneeded.take().store(true, Ordering::SeqCst);
        self.asked.borrow_mut().clear();
    }

    /// No copy is shown any more. Returns them, to be dropped, which removes them, once the engine has let go.
    fn let_go(&self) -> Vec<Version> {
        let all: Vec<_> = self.so_far.borrow_mut().drain().collect();
        let drop_model = |(run, version): (PathBuf, Version)| {
            self.models.borrow_mut().remove(&run);
            self.outlines.borrow_mut().remove(&run);
            version
        };
        all.into_iter().map(drop_model).collect()
    }

    fn next_id(&self) -> u64 {
        self.ids.set(self.ids.get() + 1);
        self.ids.get()
    }
}

pub fn connect(app: &App) {
    let window = app.window();
    let viewports = window.global::<Viewports>();
    viewports.set_all(ModelRc::from(app.viewport().rows.clone()));
    let names = ["Corner"].into_iter().chain(ANGLES.map(|a| a.0));
    let names: Vec<_> = names
        .map(|name| Choice {
            text: name.into(),
            ..Choice::default()
        })
        .collect();
    viewports.set_angles(ModelRc::from(names.as_slice()));
    viewports.set_angle_rows(ModelRc::from(app.viewport().angle_rows.clone()));
    viewports.on_across(|count, width, height, least, foot| {
        across(count.max(0) as usize, (width, height), least, foot) as i32
    });
    let this = app.clone();
    viewports.on_sized(move |written, slot, width, height| {
        // One that is going away, or is hidden with another arrangement, has no say on the slot.
        let arranged = this.viewport().arranged.get();
        if arranged.and_then(Arrangement::written) != Some(written) {
            return;
        }
        let size = (width as u32, height as u32);
        let sizes = &this.viewport().sizes;
        let old = sizes.borrow_mut().insert(slot as usize, size);
        if old.unwrap_or_default() != size {
            push(&this);
            draw(&this);
            this.camera_moved();
        }
    });
    let this = app.clone();
    viewports.on_dragged(move |slot, dx, dy, moves| {
        change(&this, slot as usize, |camera, size| {
            if moves {
                camera.pan(dx, dy, size);
            } else {
                camera.turn(dx, dy);
            }
        });
    });
    let this = app.clone();
    viewports.on_zoomed(move |slot, factor, x, y| {
        touch(&this, slot as usize);
        change(&this, slot as usize, |camera, size| {
            camera.zoom(factor, x, y, size);
        });
    });
    let this = app.clone();
    viewports.on_grabbed(move |slot| touch(&this, slot as usize));
    let this = app.clone();
    viewports.on_reset(move |slot| {
        touch(&this, slot as usize);
        let state = this.viewport();
        if let Some(run) = state.runs().get(slot as usize) {
            look_from(&this, std::slice::from_ref(run), state.first.get());
        }
    });
    let this = app.clone();
    viewports.on_angle_picked(move |i| {
        let state = this.viewport();
        let picked = ANGLES.get((i - 1) as usize);
        let look = picked.map_or(state.first.get(), |a| Look::at((a.1, a.2)));
        // Each keeps its own zoom and place.
        let runs = state.runs().into_iter();
        let looks = runs.map(|run| {
            let own = state.look(&run).turned_to(look.angle());
            (run, own)
        });
        state.common.set(Some(look.angle()));
        see(&this, looks.collect());
    });
    let this = app.clone();
    viewports.on_together_toggled(move || turn_together(&this));
}

/// The model in this slot is the one that is meant now.
pub fn touch(app: &App, slot: usize) {
    let state = app.viewport();
    let Some(run) = state.runs().into_iter().nth(slot) else {
        return;
    };
    if state.touched.replace(Some(run.clone())) != Some(run) {
        // The reference follows it.
        app.camera_moved();
    }
}

/// On: all that show take the angle of the meant one, and turn as one. Off: each stays as it is.
fn turn_together(app: &App) {
    let state = app.viewport();
    let on = !state.together.get();
    state.together.set(on);
    app.window().global::<Viewports>().set_together(on);
    if on {
        state.common.take();
        state.join();
        push(app);
        draw(app);
        app.camera_moved();
    }
}

/// Another benchmark: its camera starts at the corner.
pub fn opened(app: &App, experiment: Option<&Experiment>) {
    if arrangement(app).is_some() {
        left(app);
    }
    let state = app.viewport();
    let angles = experiment.map(|e| e.case.views.clone()).unwrap_or_default();
    // The angle of the case has a flat picture of its own.
    let near = angles
        .iter()
        .map(|v| (v.yaw, v.pitch))
        .find(|(yaw, pitch)| (yaw - CORNER.0).abs() <= 20.0 && (pitch - CORNER.1).abs() <= 15.0);
    state.first.set(Look::at(near.unwrap_or(CORNER)));
    state.start_over();
    state.picture.take();
    state.angles.replace(angles);
    state.asked.borrow_mut().clear();
    state.so_far.borrow_mut().clear();
    state.models.borrow_mut().clear();
    state.outlines.borrow_mut().clear();
    state.stuck.borrow_mut().clear();
    state.slots.borrow_mut().clear();
}

/// How the viewports stand that show now. `None`: there are none.
pub fn arrangement(app: &App) -> Option<Arrangement> {
    app.viewport().arranged.get()
}

/// Its files are collected and nobody writes them any more: only then its model may be read.
pub fn is_over(run: &Run) -> bool {
    use RunState::{Built, Done, Failed, Photographing};
    matches!(run.outcome.state, Built | Photographing | Done | Failed)
}

/// The runs that are not over, each with what its build has written so far, before `show`. Of one with nothing, no
/// model is kept.
pub fn building(app: &App, runs: Vec<(Run, Option<SoFar>)>) {
    let state = app.viewport();
    let mut changed = false;
    for (run, copy) in runs {
        changed |= match copy {
            Some(copy) => state.put(&run.dir, copy),
            None => {
                let had = state.so_far.borrow_mut().remove(&run.dir).is_some();
                if had {
                    state.models.borrow_mut().remove(&run.dir);
                    state.outlines.borrow_mut().remove(&run.dir);
                }
                had
            }
        };
    }
    if changed {
        push(app);
        draw(app);
    }
}

/// Whether this build at work has a model so far that its viewport can show.
pub fn shows_so_far(app: &App, run: &Run) -> bool {
    let state = app.viewport();
    state.so_far.borrow().contains_key(&run.dir) && state.model(run).is_some()
}

/// Nothing can be drawn in 3D here.
pub fn is_flat(app: &App) -> bool {
    app.viewport().lost.get()
}

/// Before `show`: how the viewports stand now. In another arrangement each one tells its size anew.
pub fn arrange(app: &App, arrangement: Arrangement) {
    let state = app.viewport();
    if state.arranged.replace(Some(arrangement)) != Some(arrangement) {
        let is_live = matches!(arrangement, Arrangement::Live { .. });
        let was_live = state.was_live.replace(is_live);
        // Only the page of a benchmark at work shows copies.
        if !is_live {
            state.let_go();
        }
        // How the user looked at a model at work must not favour or harm it in the ranking: there all start alike.
        if was_live && !is_live {
            state.start_over();
        }
        rearranged(app);
    }
}

/// From now on `runs` stand in the slots 0, 1, 2…, and those `ahead` may come next. A model is read as soon as its run
/// is given here, so give only runs that are over (`is_over`), or that have a model so far (`building`). False: they
/// stand there already.
pub fn show(app: &App, runs: Vec<Run>, ahead: Vec<Run>) -> bool {
    let state = app.viewport();
    begin(app);
    let is_same = {
        let slots = state.slots.borrow();
        slots.iter().map(|slot| &slot.run).eq(&runs) && *state.ahead.borrow() == ahead
    };
    if is_same {
        return false;
    }
    {
        let mut slots = state.slots.borrow_mut();
        let mut old: Vec<Option<Slot>> = slots.drain(..).map(Some).collect();
        slots.extend(runs.into_iter().map(|run| {
            // It may have moved on, as others came before it.
            let is_it =
                |slot: &&mut Option<Slot>| slot.as_ref().is_some_and(|s| s.run.dir == run.dir);
            match old.iter_mut().find(is_it).and_then(Option::take) {
                Some(slot) => Slot { run, ..slot },
                None => Slot {
                    run,
                    id: state.next_id(),
                    drawn: None,
                    flat: None,
                },
            }
        }));
    }
    state.ahead.replace(ahead);
    // Also one that comes while the pictures of an angle show is seen from there.
    if let Some(angle) = state.picture.get() {
        state.see_from(angle);
    }
    state.join();
    find(app);
    push(app);
    draw(app);
    true
}

fn rearranged(app: &App) {
    app.viewport().picture.take();
    app.viewport().sizes.borrow_mut().clear();
    app.viewport().slots.borrow_mut().clear();
    // Also those that stay.
    let window = app.window();
    let viewports = window.global::<Viewports>();
    viewports.set_round(viewports.get_round() + 1);
}

/// Builds that had no model yet may have one now.
pub fn look_again(app: &App) {
    let state = app.viewport();
    // Not those where a copy stands in: asking again would blank them meanwhile.
    let so_far = state.so_far.borrow();
    let mut models = state.models.borrow_mut();
    models.retain(|run, m| m.is_some() || so_far.contains_key(run));
    drop((so_far, models));
    find(app);
}

/// The screen, or the window, is left: nothing is drawn any more, and the models go.
pub fn left(app: &App) {
    let state = app.viewport();
    state.arranged.take();
    rearranged(app);
    state.ahead.borrow_mut().clear();
    state.stop_reading();
    draw(app);
    let mut models: Vec<PathBuf> = state.models.borrow().values().flatten().cloned().collect();
    let copies = state.let_go();
    // Also those that stand behind, or in place of, a model that is known.
    let behind = copies.iter().flat_map(|v| v.copy.iter().chain(&v.before));
    models.extend(behind.map(|copy| copy.0.path().to_path_buf()));
    let Some(engine) = state.engine() else { return };
    engine.show(Vec::new());
    app.work_on_models(
        move |_| {
            models.iter().for_each(|model| engine.forget(model));
            drop(copies);
        },
        // It may be shown again since.
        |app, ()| push(app),
    );
}

/// The flat pictures that stand in for what is not drawn, for `App::want`: that forgets what was asked before.
pub fn wants(app: &App) -> Vec<Want> {
    let state = app.viewport();
    let slots = state.slots.borrow();
    let shown = slots.iter().enumerate();
    let mut wants: Vec<Want> = shown
        .filter(|(_, slot)| {
            // Flat pictures take the place of what stands in for a model that cannot be shown, or is not there.
            let dir = &slot.run.dir;
            let is_wanted =
                slot.drawn.is_none() || state.is_stuck(dir) || state.instead(dir).is_some();
            is_wanted || state.picture.get().is_some()
        })
        .filter(|(_, slot)| state.is_measured(&slot.run) && !is_building(&slot.run))
        .filter_map(|(i, slot)| want(state, &slot.run, state.size(i)))
        .collect();
    // For a moment the next one is flat too.
    let ahead = state.ahead.borrow();
    let ahead = ahead
        .iter()
        .filter(|run| state.is_measured(run) && !is_building(run));
    wants.extend(ahead.filter_map(|run| want(state, run, state.size(0))));
    // Where only pictures turn, a few of them find the rest of the turn in memory.
    let shown = slots.iter().enumerate();
    let shown: Vec<_> = shown.filter(|(i, _)| state.size(*i).0 > 0).collect();
    if state.lost.get() && shown.len() <= 4 {
        let around: Vec<_> = shown
            .iter()
            .map(|(_, slot)| nearest(state, state.look(&slot.run.dir)).around(FRAMES))
            .collect();
        // The nearest ones of all before the farther ones.
        let longest = around.iter().map(Vec::len).max().unwrap_or(0);
        for step in 0..longest {
            let of_each = shown.iter().zip(&around);
            wants.extend(of_each.filter_map(|((i, slot), around)| {
                let path = around.get(step)?.picture(&[], &slot.run);
                Some(Want {
                    path,
                    ..want(state, &slot.run, state.size(*i))?
                })
            }));
        }
    }
    wants
}

/// The angle of the flat pictures that is nearest to this camera.
fn nearest(state: &State, look: Look) -> turn::Camera {
    turn::Camera::nearest_to(&state.angles.borrow(), look.yaw, look.pitch)
}

/// The angle of the flat pictures that is nearest to the camera of the model that is meant: for the reference beside
/// the models.
pub fn angle(app: &App) -> turn::Camera {
    let state = app.viewport();
    nearest(state, state.meant_look())
}

/// The angle of the case that the pictures of all that show are from, if they are all from one.
pub fn angle_of_all(app: &App) -> Option<usize> {
    let state = app.viewport();
    let runs = state.runs().into_iter();
    let mut views = runs.map(|run| nearest(state, state.look(&run)).view);
    let first = views.next().unwrap_or_else(|| angle(app).view);
    first.filter(|_| views.all(|view| view == first))
}

/// The one where the camera starts: for small pictures that do not turn with it.
pub fn first_angle(app: &App) -> turn::Camera {
    let state = app.viewport();
    nearest(state, state.first.get())
}

/// The angle of the case whose pictures show.
pub fn picture(app: &App) -> Option<usize> {
    app.viewport().picture.get()
}

/// The flat pictures from this angle of the case, those a reviewer sees, stand in place of the models until these are
/// turned or moved. `None`: the models are back, seen from there.
pub fn show_picture(app: &App, angle: Option<usize>) {
    let state = app.viewport();
    if angle.is_some_and(|angle| !state.see_from(angle)) {
        return;
    }
    state.picture.set(angle);
    push(app);
    draw(app);
    app.camera_moved();
}

/// How many tiles stand side by side so that they are as large as they can be, with `foot` for the words under each.
/// When they get much smaller than `least`, so many that they are about that large, and the rest is scrolled to.
fn across(count: usize, (width, height): (f32, f32), least: f32, foot: f32) -> usize {
    const GAP: f32 = 12.0;
    let size = |across: usize| {
        let down = count.div_ceil(across);
        let wide = (width - (across - 1) as f32 * GAP) / across as f32;
        let high = (height - (down - 1) as f32 * GAP) / down as f32 - foot;
        // Of equal ones those that fill more of the window.
        (wide / WIDE).min(high) + (wide * high).max(0.0).sqrt() / 1000.0
    };
    let best = (1..=count).max_by(|a, b| size(*a).total_cmp(&size(*b)));
    let fits = ((width + GAP) / (least * WIDE + GAP)).floor().max(1.0) as usize;
    match best {
        Some(best) if size(best) >= least * 0.75 => best,
        _ => fits.min(count.max(1)),
    }
}

/// Shift and an arrow turn, Ctrl and an arrow move, + and - zoom, Home goes back to the start. False: another key.
pub fn key(app: &App, text: &str, shift: bool, control: bool) -> bool {
    use slint::platform::Key;
    let is = |key: Key| text == slint::SharedString::from(key).as_str();
    let state = app.viewport();
    // The one touched last, or else the first that is in sight.
    let slot = {
        let is_seen = |i: &usize| state.size(*i).0 > 0;
        let count = state.slots.borrow().len();
        let touched = state.touched().filter(is_seen);
        touched.or_else(|| (0..count).find(is_seen)).unwrap_or(0)
    };
    let turned = |turn: &dyn Fn(Look) -> Look| {
        if let Some(run) = state.runs().get(slot) {
            look_from(app, std::slice::from_ref(run), turn(state.look(run)));
        }
    };
    match text {
        "+" | "=" if !control => turned(&|look| look.zoomed(KEY_ZOOM)),
        "-" if !control => turned(&|look| look.zoomed(1.0 / KEY_ZOOM)),
        _ if is(Key::Home) => look_from(app, &state.runs(), state.first.get()),
        _ if shift || control => {
            let (x, y) = if is(Key::LeftArrow) {
                (-1.0, 0.0)
            } else if is(Key::RightArrow) {
                (1.0, 0.0)
            } else if is(Key::UpArrow) {
                (0.0, -1.0)
            } else if is(Key::DownArrow) {
                (0.0, 1.0)
            } else {
                return false;
            };
            if control {
                change(app, slot, |camera, size| {
                    let step = size.0.min(size.1) as f32 / 12.0;
                    camera.pan(x * step, y * step, size);
                });
            } else {
                turned(&|look| Look {
                    yaw: (look.yaw - x * KEY_TURN).rem_euclid(360.0),
                    pitch: (look.pitch + y * KEY_TURN).clamp(-90.0, 90.0),
                    ..look
                });
            }
        }
        _ => return false,
    }
    true
}

/// Moves the camera as this slot shows it: that of its run.
fn change(app: &App, slot: usize, change: impl FnOnce(&mut Camera, (u32, u32))) {
    let state = app.viewport();
    let size = state.size(slot);
    let camera = {
        let slots = state.slots.borrow();
        let slot = slots.get(slot).filter(|_| size.0 > 0);
        slot.map(|s| {
            let look = state.look(&s.run.dir);
            (s.run.dir.clone(), look, state.camera(look, &s.run, size))
        })
    };
    let Some((run, look, mut camera)) = camera else {
        return;
    };
    let before = camera.zoom;
    change(&mut camera, size);
    let zoom = (look.zoom * (camera.zoom / before)).max(LEAST_ZOOM);
    let look = Look {
        yaw: camera.yaw,
        pitch: camera.pitch,
        zoom,
        middle: back(look, zoom).unwrap_or_else(|| camera.middle((1, 1))),
    };
    look_from(app, &[run], look);
}

/// Looks at these runs from there. While they turn together, the others that show take the angle along.
fn look_from(app: &App, runs: &[PathBuf], look: Look) {
    let state = app.viewport();
    let mut looked: Vec<_> = runs.iter().map(|run| (run.clone(), look)).collect();
    if state.is_together() {
        state.common.set(Some(look.angle()));
        let others = state.runs().into_iter().filter(|run| !runs.contains(run));
        looked.extend(others.map(|run| {
            let own = state.look(&run).turned_to(look.angle());
            (run, own)
        }));
    }
    see(app, looked);
}

/// Each of these runs is looked at from there now.
fn see(app: &App, looked: Vec<(PathBuf, Look)>) {
    let state = app.viewport();
    let had_picture = state.picture.take().is_some();
    let changed = had_picture || looked.iter().any(|(run, look)| state.look(run) != *look);
    state.looks.borrow_mut().extend(looked);
    if changed {
        push(app);
        draw(app);
        app.camera_moved();
    }
}

/// Nothing of its folder is read yet: no model, and it has no flat pictures.
fn is_building(run: &Run) -> bool {
    run.outcome.state == RunState::Building
}

fn want(state: &State, run: &Run, size: (u32, u32)) -> Option<Want> {
    let first = state.camera(state.first.get(), run, size);
    let side = (first.pixels(size).ceil() as u32).clamp(1, FLAT);
    let angle = nearest(state, state.look(&run.dir));
    let angles = state.angles.borrow();
    (size.0 > 0).then(|| Want {
        path: angle.picture(&angles, run),
        width: side,
        height: side,
        padded: false,
    })
}

/// The engine, when it is needed for the first time.
fn begin(app: &App) {
    let state = app.viewport();
    if state.engine.borrow().is_none() && !state.lost.get() {
        let engine = state
            .start
            .borrow()
            .as_ref()
            .map(|start| start(teller(state.fresh.clone(), app.post())));
        state.lost.set(engine.is_none());
        state.engine.replace(engine);
    }
    let window = app.window();
    window.global::<Viewports>().set_flat(state.lost.get());
}

/// Takes what the engine tells on its thread over to the UI thread.
fn teller(fresh: Arc<Mutex<Fresh>>, post: Post) -> Tell {
    Box::new(move |event| match event {
        Event::Drawn(drawn) => {
            let Drawn {
                id,
                model,
                width,
                height,
                pixels,
                ..
            } = drawn;
            let mut picture = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
            // Without the alpha, which is full: that is drawn faster.
            let to = picture.make_mut_slice().iter_mut();
            for (to, from) in to.zip(pixels.as_chunks::<4>().0) {
                *to = Rgb8Pixel::new(from[0], from[1], from[2]);
            }
            let mut all = fresh.lock().unwrap_or_else(|e| e.into_inner());
            all.pictures.insert(id, (model, picture));
            if !std::mem::replace(&mut all.told, true) {
                drop(all);
                post.send(Box::new(came));
            }
        }
        Event::Failed { model, error } => post.send(Box::new(move |app| {
            // Without the name of the file: whose it is may be hidden.
            eprintln!("A model cannot be shown: {error}");
            let state = app.viewport();
            state.stuck.borrow_mut().insert(model.clone());
            if state.fall_back(&model) {
                push(app);
            }
            draw(app);
            app.camera_moved();
        })),
        Event::Lost(error) => post.send(Box::new(move |app| {
            eprintln!("Models are shown as pictures: {error}");
            let state = app.viewport();
            state.lost.set(true);
            state.engine.take();
            state.stop_reading();
            // Nothing draws them any more.
            drop(state.let_go());
            for slot in state.slots.borrow_mut().iter_mut() {
                slot.drawn = None;
            }
            app.window().global::<Viewports>().set_flat(true);
            draw(app);
            app.camera_moved();
        })),
    })
}

/// Pictures of the engine are there.
fn came(app: &App) {
    let state = app.viewport();
    let pictures = {
        let mut fresh = state.fresh.lock().unwrap_or_else(|e| e.into_inner());
        fresh.told = false;
        std::mem::take(&mut fresh.pictures)
    };
    if state.lost.get() {
        return;
    }
    let mut slots = state.slots.borrow_mut();
    for (id, (model, picture)) in pictures {
        if let Some(slot) = slots.iter_mut().find(|slot| slot.id == id) {
            let size = (picture.width(), picture.height());
            slot.drawn = Some((Image::from_rgb8(picture), size));
            // Until the newer model is ready, pictures of the one before it still come.
            if state.is_update(&slot.run.dir) && state.model(&slot.run).is_some_and(|m| m == model)
            {
                state.has_updated(&slot.run.dir);
            }
        }
    }
    drop(slots);
    draw(app);
}

/// Asks where the models are, of the runs that were not asked for.
fn find(app: &App) {
    let state = app.viewport();
    let unknown: Vec<PathBuf> = {
        let (slots, ahead) = (state.slots.borrow(), state.ahead.borrow());
        let (models, mut asked) = (state.models.borrow(), state.asked.borrow_mut());
        let so_far = state.so_far.borrow();
        let runs = slots.iter().map(|slot| &slot.run).chain(ahead.iter());
        runs.filter(|run| !is_building(run))
            .map(|run| &run.dir)
            .filter(|dir| {
                // A copy stands for it, from the time when it was at work.
                let is_copy = so_far
                    .get(*dir)
                    .is_some_and(|v| v.copy.is_some() && !v.is_final);
                (!models.contains_key(*dir) || is_copy) && asked.insert((*dir).clone())
            })
            .cloned()
            .collect()
    };
    if unknown.is_empty() || state.lost.get() {
        state
            .asked
            .borrow_mut()
            .retain(|dir| !unknown.contains(dir));
        return;
    }
    // One after the other, so that the first one shows soon.
    for dir in unknown {
        let of = dir.clone();
        let copy = state.so_far.borrow().get(&dir).and_then(|v| v.copy.clone());
        let unneeded = state.unneeded.borrow().clone();
        let was_unneeded = unneeded.clone();
        app.work_on_models(
            move |source| {
                // Also between the steps: each may read a large file.
                let is_unneeded = || unneeded.load(Ordering::SeqCst);
                if is_unneeded() {
                    return None;
                }
                let model = source.model(&of);
                // The same as the copy that shows: that one stays, and nothing flashes.
                let same = copy.zip(model.as_deref());
                if same.is_some_and(|(copy, model)| is_same(copy.0.path(), model, &is_unneeded)) {
                    return None;
                }
                if is_unneeded() {
                    return None;
                }
                // One that cannot be measured cannot be drawn either, and the engine says so.
                let measured = |m| Outline::read_until(m, &is_unneeded).ok();
                let outline = model.as_deref().and_then(measured);
                Some((model, outline))
            },
            move |app, found| {
                let state = app.viewport();
                // Left since: it is asked for anew when it is shown again.
                if was_unneeded.load(Ordering::SeqCst) {
                    return;
                }
                state.asked.borrow_mut().remove(&dir);
                match found {
                    Some((model, outline)) => state.take_over(dir, model, outline),
                    None => {
                        if let Some(version) = state.so_far.borrow_mut().get_mut(&dir) {
                            version.is_final = true;
                        }
                    }
                }
                push(app);
                draw(app);
                app.camera_moved();
            },
        );
    }
}

/// Whether the two files hold the same bytes. Not said of one that cannot be read, nor once `stop` says that nobody
/// wants to know.
fn is_same(one: &Path, other: &Path, stop: &dyn Fn() -> bool) -> bool {
    const PIECE: u64 = 1 << 20;
    let compare = || -> io::Result<bool> {
        let (mut one, mut other) = (File::open(one)?, File::open(other)?);
        let mut left = one.metadata()?.len();
        if other.metadata()?.len() != left {
            return Ok(false);
        }
        let mut pieces = [vec![0; PIECE as usize], vec![0; PIECE as usize]];
        while left > 0 && !stop() {
            let length = left.min(PIECE);
            let [of_one, of_other] = pieces.each_mut().map(|p| &mut p[..length as usize]);
            one.read_exact(of_one)?;
            other.read_exact(of_other)?;
            if of_one != of_other {
                return Ok(false);
            }
            left -= length;
        }
        Ok(left == 0)
    };
    compare().unwrap_or(false)
}

/// Tells the engine what shows now.
fn push(app: &App) {
    let state = app.viewport();
    let Some(engine) = state.engine() else { return };
    let is_still = app.kit().reduced_motion();
    let turning = if is_still { Duration::ZERO } else { MORPH };
    let view = |id: u64, run: &Run, size: (u32, u32), look: Look| {
        Some(View {
            id,
            model: state.model(run)?,
            width: size.0,
            height: size.1,
            camera: state.camera(look, run, size),
            pitches: state.pitches(),
            update: state.is_update(&run.dir).then_some(turning),
        })
    };
    let slots = state.slots.borrow();
    let shown = slots.iter().enumerate();
    let mut views: Vec<View> = shown
        .filter(|(i, _)| state.size(*i).0 > 0)
        .filter_map(|(i, slot)| {
            let look = state.look(&slot.run.dir);
            view(slot.id, &slot.run, state.size(i), look)
        })
        .collect();
    // Drawn once only, from where the camera starts, so that the model is loaded. Nobody has the ids.
    let ahead = state.ahead.borrow();
    let first = state.first.get();
    let next = ahead.iter().enumerate();
    views.extend(next.filter_map(|(i, run)| view(u64::MAX - i as u64, run, state.size(0), first)));
    engine.show(views);
}

/// What each slot shows. Also when flat pictures came.
pub fn draw(app: &App) {
    let state = app.viewport();
    // Copies that flat pictures took the place of.
    let mut done_with = Vec::new();
    let row = |(i, slot): (usize, &mut Slot)| {
        let size = state.size(i);
        let instead = state.instead(&slot.run.dir).is_some();
        // A copy that stands in is not "only a picture".
        let mut stuck = !state.lost.get() && !instead && state.is_stuck(&slot.run.dir);
        let drawn = slot.drawn.as_ref().filter(|_| !stuck);
        let drawn = drawn.map(|(picture, (width, height))| ModelView {
            picture: picture.clone(),
            width: *width as f32,
            height: *height as f32,
            so_far: if instead { words::SO_FAR } else { "" }.into(),
            ..ModelView::default()
        });
        // It has no flat pictures, and that it has no model so far is nothing to say.
        if is_building(&slot.run) {
            return drawn.unwrap_or_default();
        }
        let is_picture = state.picture.get().is_some();
        if let Some(drawn) = drawn.clone().filter(|_| !is_picture && !instead) {
            return drawn;
        }
        if !state.is_measured(&slot.run) {
            return ModelView::default();
        }
        let there = want(state, &slot.run, size).and_then(|want| app.picture(&want));
        if there.is_some() {
            slot.flat = there;
            // Flat pictures of the finished build: the copy that stood in has done its part.
            if instead {
                done_with.extend(state.so_far.borrow_mut().remove(&slot.run.dir));
                slot.drawn = None;
                stuck = state.is_stuck(&slot.run.dir);
            }
        } else if let Some(drawn) = drawn {
            // Until the picture is there.
            return drawn;
        }
        let Some(flat) = &slot.flat else {
            return ModelView {
                stuck,
                none: !state.lost.get() && state.model(&slot.run).is_none(),
                ..ModelView::default()
            };
        };
        let camera = state.camera(state.look(&slot.run.dir), &slot.run, size);
        let (x, y) = camera.middle(size);
        let side = camera.pixels(size);
        ModelView {
            picture: flat.image.clone(),
            ground: flat.ground,
            x,
            y,
            width: side,
            height: side,
            stuck,
            ..ModelView::default()
        }
    };
    let rows = {
        let mut slots = state.slots.borrow_mut();
        slots.iter_mut().enumerate().map(row).collect()
    };
    update(&state.rows, rows);
    // The engine lets go of them before they are removed.
    if !done_with.is_empty() {
        push(app);
        drop(done_with);
    }
    // An angle is marked when all that show are seen from it.
    let looks: Vec<Look> = state.runs().iter().map(|run| state.look(run)).collect();
    let at = [state.first.get()]
        .into_iter()
        .chain(ANGLES.map(|a| Look::at((a.1, a.2))))
        .position(|a| {
            let is_there = |look: &Look| (look.yaw, look.pitch) == (a.yaw, a.pitch);
            !looks.is_empty() && looks.iter().all(is_there)
        });
    let window = app.window();
    let viewports = window.global::<Viewports>();
    viewports.set_angle(at.map_or(-1, |i| i as i32));
    let names = ["Corner"].into_iter().chain(ANGLES.map(|a| a.0));
    let rows = names.enumerate().map(|(i, name)| MenuRow {
        text: name.into(),
        checked: at == Some(i),
        ..MenuRow::default()
    });
    update(&state.angle_rows, rows.collect());
}

/// Whether something that could be drawn in 3D is not yet, or in another size: for tests with the real engine, which
/// wait for it.
pub fn is_drawing(app: &App) -> bool {
    let state = app.viewport();
    let slots = state.slots.borrow();
    let mut shown = slots.iter().enumerate();
    shown.any(|(i, slot)| {
        let size = state.size(i);
        let there = slot.drawn.as_ref().is_some_and(|(_, drawn)| *drawn == size);
        let is_drawn = there && !state.is_update(&slot.run.dir);
        size.0 > 0 && !is_drawn && state.model(&slot.run).is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tiles_of_an_overview_are_as_large_as_fits() {
        let at = |count, width, height| across(count, (width, height), 230.0, 0.0);
        assert_eq!(at(1, 1200.0, 670.0), 1);
        assert_eq!(at(4, 1200.0, 670.0), 2);
        assert_eq!(at(6, 1200.0, 670.0), 3);
        // More than fit: as many as are still large enough.
        assert_eq!(at(18, 1200.0, 670.0), 4);
        assert_eq!(at(0, 1200.0, 670.0), 1);
        // A little smaller, all of them show.
        assert_eq!(across(4, (836.0, 352.0), 190.0, 0.0), 2);
        // Two rows of words cost more than one.
        assert_eq!(across(3, (1200.0, 560.0), 230.0, 46.0), 3);
    }
}
