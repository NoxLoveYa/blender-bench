//! Models in 3D, for any screen. A screen puts `Viewport`s with slots 0, 1, 2… into its `.slint` file and says with
//! `show` which run stands in which slot; the rest is done here. All viewports share one camera. Until a model is
//! drawn, and for good when it cannot be, its flat picture from nearest to the camera stands at the same place.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use bench::{Experiment, Run, View as Angle};
use slint::{ComponentHandle as _, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};
pub use viewer::{Camera, Drawn, Error, Event, Outline, Problem, View, Viewer};

use crate::App;
use crate::jobs::Post;
use crate::pictures::{Shown, Want};
use crate::screens::turn;
use crate::screens::update;
use crate::ui::{Choice, ModelView, Viewports};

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

/// Where all viewports look from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    yaw: f32,
    pitch: f32,
    /// 1: the model fills the viewport.
    zoom: f32,
    /// As that of `Camera`, from where the model is in the middle of the viewport.
    target: [f32; 3],
}

impl Look {
    fn at((yaw, pitch): (f32, f32)) -> Self {
        Self {
            yaw,
            pitch,
            zoom: 1.0,
            target: [0.0; 3],
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::at(CORNER)
    }
}

/// The pictures that came since the UI thread last looked, by the ids of their views.
#[derive(Default)]
struct Fresh {
    pictures: HashMap<u64, SharedPixelBuffer<Rgb8Pixel>>,
    /// The UI thread is on its way.
    told: bool,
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
    look: Cell<Look>,
    /// Where it starts.
    first: Cell<Look>,
    angles: RefCell<Vec<Angle>>,
    /// In pixels, by slot. 0: out of sight.
    sizes: RefCell<HashMap<usize, (u32, u32)>>,
    slots: RefCell<Vec<Slot>>,
    /// Those that come next: their models are loaded already.
    ahead: RefCell<Vec<Run>>,
    /// By the folder of the run: its model, or that it has none. Not in it: not asked for yet.
    models: RefCell<HashMap<PathBuf, Option<PathBuf>>>,
    /// By the folder of the run, of those with a model that could be measured.
    outlines: RefCell<HashMap<PathBuf, Outline>>,
    asked: RefCell<HashSet<PathBuf>>,
    /// The models that cannot be shown.
    stuck: RefCell<HashSet<PathBuf>>,
    ids: Cell<u64>,
    fresh: Arc<Mutex<Fresh>>,
    rows: Rc<VecModel<ModelView>>,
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

    /// What shows the whole of this one from there.
    fn filling(&self, look: Look, run: &Run, size: (u32, u32)) -> Camera {
        let outline = self.outlines.borrow().get(&run.dir).copied();
        let outline = outline.unwrap_or_else(|| {
            let checks = run.outcome.checks.as_ref();
            Outline::of_box(checks.map_or([0.0; 3], |c| c.size))
        });
        Camera::filling(&outline, &self.pitches(), (look.yaw, look.pitch), size)
    }

    fn camera(&self, look: Look, run: &Run, size: (u32, u32)) -> Camera {
        let fills = self.filling(look, run, size);
        Camera {
            zoom: look.zoom * fills.zoom,
            target: std::array::from_fn(|i| look.target[i] + fills.target[i]),
            ..fills
        }
    }

    /// Whether it is known how large this one is to be shown: a picture before that would jump.
    fn is_measured(&self, run: &Run) -> bool {
        self.lost.get() || self.models.borrow().contains_key(&run.dir)
    }

    /// The model of this run, if it is known to have one that can be shown.
    fn model(&self, run: &Run) -> Option<PathBuf> {
        let model = self.models.borrow().get(&run.dir).cloned().flatten()?;
        (!self.lost.get() && !self.stuck.borrow().contains(&model)).then_some(model)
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
    let this = app.clone();
    viewports.on_sized(move |slot, width, height| {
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
        change(&this, slot as usize, |camera, size| {
            camera.zoom(factor, x, y, size);
        });
    });
    let this = app.clone();
    viewports.on_reset(move || look_from(&this, this.viewport().first.get()));
    let this = app.clone();
    viewports.on_angle_picked(move |i| {
        let picked = ANGLES.get((i - 1) as usize);
        let look = picked.map_or(this.viewport().first.get(), |a| Look::at((a.1, a.2)));
        look_from(&this, look);
    });
}

/// Another benchmark: its camera starts at the corner.
pub fn opened(app: &App, experiment: Option<&Experiment>) {
    let state = app.viewport();
    let angles = experiment.map(|e| e.case.views.clone()).unwrap_or_default();
    // The angle of the case has a flat picture of its own.
    let near = angles
        .iter()
        .map(|v| (v.yaw, v.pitch))
        .find(|(yaw, pitch)| (yaw - CORNER.0).abs() <= 20.0 && (pitch - CORNER.1).abs() <= 15.0);
    state.first.set(Look::at(near.unwrap_or(CORNER)));
    state.look.set(state.first.get());
    state.angles.replace(angles);
    state.models.borrow_mut().clear();
    state.outlines.borrow_mut().clear();
    state.stuck.borrow_mut().clear();
    state.slots.borrow_mut().clear();
}

/// From now on `runs` stand in the slots 0, 1, 2…, and those `ahead` may come next.
pub fn show(app: &App, runs: Vec<Run>, ahead: Vec<Run>) {
    let state = app.viewport();
    begin(app);
    {
        let mut slots = state.slots.borrow_mut();
        let mut old: Vec<Option<Slot>> = slots.drain(..).map(Some).collect();
        slots.extend(runs.into_iter().enumerate().map(|(i, run)| {
            let there = old.get_mut(i).and_then(Option::take);
            match there.filter(|slot| slot.run.dir == run.dir) {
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
    find(app);
    push(app);
    draw(app);
}

/// Another arrangement: each viewport of it tells its size anew.
pub fn rearranged(app: &App) {
    app.viewport().sizes.borrow_mut().clear();
    app.viewport().slots.borrow_mut().clear();
    // Also those that stay.
    let window = app.window();
    let viewports = window.global::<Viewports>();
    viewports.set_round(viewports.get_round() + 1);
}

/// Builds that had no model yet may have one now.
pub fn look_again(app: &App) {
    app.viewport()
        .models
        .borrow_mut()
        .retain(|_, m| m.is_some());
    find(app);
}

/// The screen is left: nothing is drawn any more, and the models go.
pub fn left(app: &App) {
    let state = app.viewport();
    rearranged(app);
    state.ahead.borrow_mut().clear();
    draw(app);
    let Some(engine) = state.engine() else { return };
    engine.show(Vec::new());
    let models: Vec<PathBuf> = state.models.borrow().values().flatten().cloned().collect();
    app.work(
        move |_| models.iter().for_each(|model| engine.forget(model)),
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
        .filter(|(_, slot)| slot.drawn.is_none() && state.is_measured(&slot.run))
        .filter_map(|(i, slot)| want(state, &slot.run, state.size(i)))
        .collect();
    // For a moment the next one is flat too.
    let ahead = state.ahead.borrow();
    let ahead = ahead.iter().filter(|run| state.is_measured(run));
    wants.extend(ahead.filter_map(|run| want(state, run, state.size(0))));
    wants
}

/// The angle of the flat pictures that is nearest to the camera, also for the reference beside the models.
pub fn angle(app: &App) -> turn::Camera {
    let state = app.viewport();
    let look = state.look.get();
    turn::Camera::nearest_to(&state.angles.borrow(), look.yaw, look.pitch)
}

/// The one where the camera starts: for small pictures that do not turn with it.
pub fn first_angle(app: &App) -> turn::Camera {
    let state = app.viewport();
    let look = state.first.get();
    turn::Camera::nearest_to(&state.angles.borrow(), look.yaw, look.pitch)
}

/// Shift and an arrow turn, Ctrl and an arrow move, + and - zoom, Home goes back to the start. False: another key.
pub fn key(app: &App, text: &str, shift: bool, control: bool) -> bool {
    use slint::platform::Key;
    let is = |key: Key| text == slint::SharedString::from(key).as_str();
    let state = app.viewport();
    let zoomed = |by: f32| {
        let look = state.look.get();
        Look {
            zoom: (look.zoom * by).clamp(LEAST_ZOOM, 30.0),
            ..look
        }
    };
    let look = match text {
        "+" | "=" if !control => zoomed(KEY_ZOOM),
        "-" if !control => zoomed(1.0 / KEY_ZOOM),
        _ if is(Key::Home) => state.first.get(),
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
                change(app, 0, |camera, size| {
                    let step = size.0.min(size.1) as f32 / 12.0;
                    camera.pan(x * step, y * step, size);
                });
                return true;
            }
            let look = state.look.get();
            Look {
                yaw: (look.yaw - x * KEY_TURN).rem_euclid(360.0),
                pitch: (look.pitch + y * KEY_TURN).clamp(-90.0, 90.0),
                ..look
            }
        }
        _ => return false,
    };
    look_from(app, look);
    true
}

/// Moves the camera as this slot shows it, and so all of them.
fn change(app: &App, slot: usize, change: impl FnOnce(&mut Camera, (u32, u32))) {
    let state = app.viewport();
    let size = state.size(slot);
    let look = state.look.get();
    let camera = {
        let slots = state.slots.borrow();
        let slot = slots.get(slot).filter(|_| size.0 > 0);
        slot.map(|s| {
            (
                state.filling(look, &s.run, size),
                state.camera(look, &s.run, size),
            )
        })
    };
    let Some((fills, mut camera)) = camera else {
        return;
    };
    let zoom = camera.zoom;
    change(&mut camera, size);
    look_from(
        app,
        Look {
            yaw: camera.yaw,
            pitch: camera.pitch,
            zoom: (look.zoom * camera.zoom / zoom).max(LEAST_ZOOM),
            target: std::array::from_fn(|i| camera.target[i] - fills.target[i]),
        },
    );
}

fn look_from(app: &App, look: Look) {
    if app.viewport().look.replace(look) != look {
        push(app);
        draw(app);
        app.camera_moved();
    }
}

fn want(state: &State, run: &Run, size: (u32, u32)) -> Option<Want> {
    let first = state.camera(state.first.get(), run, size);
    let side = (first.pixels(size).ceil() as u32).clamp(1, FLAT);
    let look = state.look.get();
    let angles = state.angles.borrow();
    let angle = turn::Camera::nearest_to(&angles, look.yaw, look.pitch);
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
            all.pictures.insert(id, picture);
            if !std::mem::replace(&mut all.told, true) {
                drop(all);
                post.send(Box::new(came));
            }
        }
        Event::Failed { model, error } => post.send(Box::new(move |app| {
            // Without the name of the file: whose it is may be hidden.
            eprintln!("A model is shown as a picture: {error}");
            app.viewport().stuck.borrow_mut().insert(model);
            draw(app);
            app.camera_moved();
        })),
        Event::Lost(error) => post.send(Box::new(move |app| {
            eprintln!("Models are shown as pictures: {error}");
            let state = app.viewport();
            state.lost.set(true);
            state.engine.take();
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
    for (id, picture) in pictures {
        if let Some(slot) = slots.iter_mut().find(|slot| slot.id == id) {
            let size = (picture.width(), picture.height());
            slot.drawn = Some((Image::from_rgb8(picture), size));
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
        let runs = slots.iter().map(|slot| &slot.run).chain(ahead.iter());
        runs.map(|run| &run.dir)
            .filter(|dir| !models.contains_key(*dir) && asked.insert((*dir).clone()))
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
        app.work(
            move |source| {
                let model = source.model(&of);
                // One that cannot be measured cannot be drawn either, and the engine says so.
                let outline = model.as_deref().and_then(|m| Outline::read(m).ok());
                (model, outline)
            },
            |app, (model, outline)| {
                let state = app.viewport();
                state.asked.borrow_mut().remove(&dir);
                if let Some(outline) = outline {
                    state.outlines.borrow_mut().insert(dir.clone(), outline);
                }
                state.models.borrow_mut().insert(dir, model);
                push(app);
                draw(app);
                app.camera_moved();
            },
        );
    }
}

/// Tells the engine what shows now.
fn push(app: &App) {
    let state = app.viewport();
    let Some(engine) = state.engine() else { return };
    let look = state.look.get();
    let view = |id: u64, run: &Run, size: (u32, u32), look: Look| {
        Some(View {
            id,
            model: state.model(run)?,
            width: size.0,
            height: size.1,
            camera: state.camera(look, run, size),
            pitches: state.pitches(),
        })
    };
    let slots = state.slots.borrow();
    let shown = slots.iter().enumerate();
    let mut views: Vec<View> = shown
        .filter(|(i, _)| state.size(*i).0 > 0)
        .filter_map(|(i, slot)| view(slot.id, &slot.run, state.size(i), look))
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
    let look = state.look.get();
    let row = |(i, slot): (usize, &mut Slot)| {
        let size = state.size(i);
        let stuck = !state.lost.get() && {
            let models = state.models.borrow();
            let model = models.get(&slot.run.dir).and_then(Option::as_ref);
            model.is_some_and(|m| state.stuck.borrow().contains(m))
        };
        if let Some((picture, (width, height))) = slot.drawn.as_ref().filter(|_| !stuck) {
            return ModelView {
                picture: picture.clone(),
                width: *width as f32,
                height: *height as f32,
                ..ModelView::default()
            };
        }
        if !state.is_measured(&slot.run) {
            return ModelView::default();
        }
        let there = want(state, &slot.run, size).and_then(|want| app.picture(&want));
        if there.is_some() {
            slot.flat = there;
        }
        let Some(flat) = &slot.flat else {
            return ModelView {
                stuck,
                ..ModelView::default()
            };
        };
        let camera = state.camera(look, &slot.run, size);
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
        }
    };
    let rows = {
        let mut slots = state.slots.borrow_mut();
        slots.iter_mut().enumerate().map(row).collect()
    };
    update(&state.rows, rows);
    let at = [state.first.get()]
        .into_iter()
        .chain(ANGLES.map(|a| Look::at((a.1, a.2))))
        .position(|a| (a.yaw, a.pitch) == (look.yaw, look.pitch));
    let window = app.window();
    let viewports = window.global::<Viewports>();
    viewports.set_angle(at.map_or(-1, |i| i as i32));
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
        size.0 > 0 && !there && state.model(&slot.run).is_some()
    })
}
