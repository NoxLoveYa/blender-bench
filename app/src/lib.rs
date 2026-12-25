//! The window of Blender Bench. A library beside the binary, so that the tests can open it.

mod app;
mod args;
mod art;
mod jobs;
mod pictures;
pub mod preferences;
mod reviews;
mod screens;
pub mod source;
pub mod viewport;
mod watch;
mod words;

/// What the `.slint` files make.
pub mod ui {
    slint::include_modules!();
    nuk::glue!(MainWindow);
}

pub use app::App;
pub use args::{Args, HIDDEN};
