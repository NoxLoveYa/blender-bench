//! Opens the demo. One window per test: each runs on a thread of its own.

use std::sync::Arc;

use blender_bench::App;
use blender_bench::source::{Demo, Source};
use blender_bench::ui::{Frame, MainWindow, Tokens};
use nuk::testing;
use slint::ComponentHandle as _;

/// 14:00 on 24 December 2026, UTC.
pub const NOW: u64 = 1_798_120_800;

fn now() -> u64 {
    NOW
}

pub struct Opened {
    pub window: MainWindow,
    pub app: App,
}

pub fn open(width: u32, height: u32) -> Opened {
    open_with(Arc::new(Demo::new(NOW)), width, height)
}

pub fn open_with(source: Arc<dyn Source>, width: u32, height: u32) -> Opened {
    let window = testing::open(MainWindow::new, width, height);
    // As on Windows: the kit's own buttons of the window.
    window.global::<Frame>().set_custom(true);
    let app = App::new(&window, source, now);
    window.set_name("Blender Bench".into());
    // Whatever this PC asks for.
    app.kit().set_theme(nuk::Theme::Dark);
    window.global::<Tokens>().set_reduced_motion(false);
    let opened = Opened { window, app };
    opened.settle();
    opened
}

impl Opened {
    /// Until nothing is left to load, and nothing asks for more.
    pub fn settle(&self) {
        // A new size is told while the window settles, and its pictures are loaded then.
        for _ in 0..3 {
            testing::settle();
            self.app.wait();
        }
        testing::settle();
    }
}
