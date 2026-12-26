//! Opens the demo. One window per test: each runs on a thread of its own.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use blender_bench::App;
use blender_bench::source::{Demo, Source};
use blender_bench::ui::{Frame, MainWindow, Tokens};
use blender_bench::viewport::{Drawn, Engine, Error, Event, Problem, Tell, View};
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

/// Waits for what another thread does.
pub fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "no {what}");
        thread::sleep(Duration::from_millis(5));
    }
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

/// Stands in for the graphics card: it draws plain pictures, and only when a test says so.
pub struct Stand {
    pub views: Mutex<Vec<View>>,
    pub forgotten: Mutex<Vec<PathBuf>>,
    tell: Mutex<Option<Tell>>,
}

impl Engine for Stand {
    fn show(&self, views: Vec<View>) {
        *self.views.lock().unwrap() = views;
    }

    fn forget(&self, path: &Path) {
        self.forgotten.lock().unwrap().push(path.into());
    }
}

impl Stand {
    pub fn under(opened: &Opened) -> Arc<Self> {
        let stand = Arc::new(Self {
            views: Mutex::default(),
            forgotten: Mutex::default(),
            tell: Mutex::default(),
        });
        let this = stand.clone();
        opened.app.draw_models_with(move |tell| {
            *this.tell.lock().unwrap() = Some(tell);
            this.clone()
        });
        stand
    }

    /// Everything that is asked for.
    pub fn draw(&self) {
        self.draw_as(|view| view.model.clone());
    }

    /// The same, but while the newer version is not ready the viewer still draws this one.
    pub fn draw_older(&self, model: &Path) {
        self.draw_as(|_| model.into());
    }

    fn draw_as(&self, model: impl Fn(&View) -> PathBuf) {
        for view in self.views.lock().unwrap().clone() {
            self.say(Event::Drawn(Drawn {
                id: view.id,
                model: model(&view),
                width: view.width,
                height: view.height,
                camera: view.camera,
                pixels: vec![90; (view.width * view.height * 4) as usize],
            }));
        }
    }

    pub fn fail(&self, model: PathBuf) {
        let error = Error::new(Problem::Broken, "opus-1 is broken");
        self.say(Event::Failed { model, error });
    }

    pub fn lose(&self) {
        self.say(Event::Lost(Error::new(Problem::Graphics, "gone")));
    }

    fn say(&self, event: Event) {
        self.tell.lock().unwrap().as_mut().unwrap()(event);
    }
}
