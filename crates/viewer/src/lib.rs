//! Draws `.glb` models into pictures, for many viewports at once, on a graphics device of its own. It knows no window
//! and nothing of the app.
//!
//! ```no_run
//! use viewer::{Camera, Event, View, Viewer};
//!
//! let viewer = Viewer::start(|event| match event {
//!     Event::Drawn(picture) => { /* `picture.pixels` belongs into the viewport `picture.id` */ }
//!     Event::Failed { model, error } => { /* show `error` in the viewports of `model` */ }
//!     Event::Lost(_) => { /* go back to the flat pictures */ }
//! });
//! let mut camera = Camera::at(35.0, 25.0);
//! let views = |camera| {
//!     let view = |(id, model): (u64, &str)| View {
//!         id,
//!         model: model.into(),
//!         width: 400,
//!         height: 260,
//!         camera,
//!         pitches: vec![0.0, 90.0, 25.0],
//!         update: None,
//!     };
//!     [(1, "a.glb"), (2, "b.glb")].map(view).to_vec()
//! };
//! viewer.show(views(camera));
//! // At each move of a drag: all viewports turn together.
//! camera.turn(12.0, 3.0);
//! viewer.show(views(camera));
//! // A newer version of the model in the first viewport, in a file of its own: the old one turns into it.
//! let mut newer = views(camera);
//! newer[0].model = "a-2.glb".into();
//! newer[0].update = Some(viewer::MORPH);
//! viewer.show(newer);
//! ```

mod camera;
mod change;
mod draw;
mod error;
mod glb;
mod gpu;
mod load;
mod matching;
mod material;
mod morph;
mod outline;
mod scene;
#[cfg(test)]
mod tests;
mod texture;
mod viewer;

pub use camera::{Camera, TURN_PITCH};
pub use error::{Error, Problem};
pub use outline::Outline;
pub use viewer::{Drawn, Event, MORPH, View, Viewer};
