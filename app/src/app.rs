//! The state of the window: what was read, the screen that is open, and the way to the source.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bench::{Case, Experiment, Version};
use nuk::Kit;
use slint::{ComponentHandle as _, Timer, TimerMode};

use crate::figures::Counts;
use crate::jobs::{Done, Jobs};
use crate::pictures::{Cache, Loaded, Shown, Want};
use crate::screens::{averages, compare, home, menu, new, runs, version};
use crate::source::{Changed, Source};
use crate::ui::{Benchmark, Home, MainWindow, Nav, Question, Screen, Shell};
use crate::words;

/// What the main button of a question does.
type Answer = Box<dyn FnOnce(&App)>;

/// What was read last.
#[derive(Default)]
pub struct Data {
    pub cases: Vec<Case>,
    pub versions: Vec<Version>,
    /// Newest first.
    pub experiments: Vec<Experiment>,
    /// The ids of those at work.
    pub running: Vec<String>,
    /// The id of the open one.
    pub open: Option<String>,
}

impl Data {
    pub fn experiment(&self, id: &str) -> Option<&Experiment> {
        self.experiments.iter().find(|e| e.id == id)
    }

    pub fn opened(&self) -> Option<&Experiment> {
        self.experiment(self.open.as_deref()?)
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.running.iter().any(|r| r == id)
    }
}

/// Everything the UI thread knows. Clones share it.
#[derive(Clone)]
pub struct App(Rc<Inner>);

struct Inner {
    window: slint::Weak<MainWindow>,
    kit: Kit,
    source: Arc<dyn Source>,
    /// Unix seconds.
    now: fn() -> u64,
    jobs: Jobs,
    data: RefCell<Data>,
    cache: RefCell<Cache>,
    /// The experiments will be read again soon: more changes until then need no reading of their own.
    reading: Arc<AtomicBool>,
    question: RefCell<Option<Answer>>,
    second: Timer,
    screen: Cell<Screen>,
    home: home::State,
    form: new::State,
    version: version::State,
    runs: runs::State,
    compare: compare::State,
    menu: menu::State,
}

thread_local! {
    /// The one of this thread, for work that comes back to it.
    static CURRENT: RefCell<Option<App>> = const { RefCell::new(None) };
}

impl App {
    /// Connects a new window and reads the experiments.
    pub fn new(window: &MainWindow, source: Arc<dyn Source>, now: fn() -> u64) -> App {
        let app = App(Rc::new(Inner {
            window: window.as_weak(),
            kit: nuk::attach(window),
            jobs: Jobs::new(source.clone()),
            source,
            now,
            data: RefCell::default(),
            cache: RefCell::default(),
            reading: Arc::default(),
            question: RefCell::default(),
            second: Timer::default(),
            screen: Cell::new(Screen::Home),
            home: home::State::default(),
            form: new::State::default(),
            version: version::State::default(),
            runs: runs::State::default(),
            compare: compare::State::default(),
            menu: menu::State::default(),
        }));
        CURRENT.set(Some(app.clone()));
        app.connect(window);
        home::connect(&app);
        new::connect(&app);
        version::connect(&app);
        runs::connect(&app);
        compare::connect(&app);
        menu::connect(&app);
        app.refresh();
        app
    }

    fn connect(&self, window: &MainWindow) {
        let app = self.clone();
        window.global::<Nav>().on_go(move |screen| app.go(screen));
        let shell = window.global::<Shell>();
        let app = self.clone();
        shell.on_back(move || app.back());
        let app = self.clone();
        shell.on_escape(move || app.back());

        let app = self.clone();
        window.global::<Question>().on_answered(move |yes| {
            app.window().global::<Question>().set_open(false);
            let answer = app.0.question.take();
            if let Some(answer) = answer.filter(|_| yes) {
                answer(&app);
            }
        });

        let benchmark = window.global::<Benchmark>();
        let app = self.clone();
        benchmark.on_stopped(move || {
            if let Some(id) = app.data(|d| d.open.clone()) {
                app.ask_to_stop(id);
            }
        });
        let app = self.clone();
        benchmark.on_continued(move || {
            if let Some(id) = app.data(|d| d.open.clone()) {
                app.start(id);
            }
        });
    }

    /// # Panics
    /// When the window is gone. Nothing calls the app then.
    pub fn window(&self) -> MainWindow {
        self.0.window.upgrade().expect("the window is open")
    }

    pub fn kit(&self) -> &Kit {
        &self.0.kit
    }

    pub fn now(&self) -> u64 {
        (self.0.now)()
    }

    pub fn screen(&self) -> Screen {
        self.0.screen.get()
    }

    pub fn data<R>(&self, read: impl FnOnce(&Data) -> R) -> R {
        read(&self.0.data.borrow())
    }

    pub fn home(&self) -> &home::State {
        &self.0.home
    }

    pub fn form(&self) -> &new::State {
        &self.0.form
    }

    pub fn version(&self) -> &version::State {
        &self.0.version
    }

    pub fn runs(&self) -> &runs::State {
        &self.0.runs
    }

    pub fn compare(&self) -> &compare::State {
        &self.0.compare
    }

    pub fn menu(&self) -> &menu::State {
        &self.0.menu
    }

    // ---- Work on other threads ----

    /// Asks the source off the UI thread; `then` gets the answer on it.
    pub fn work<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn Source) -> T + Send + 'static,
        then: impl FnOnce(&App, T) + Send + 'static,
    ) {
        let source = self.0.source.clone();
        self.0.jobs.tasks.add(move || {
            let answer = work(&*source);
            Box::new(move |app: &App| then(app, answer))
        });
    }

    /// Reads the experiments again. Any thread may call it, and as often as it likes.
    fn refresher(&self) -> Changed {
        let (tasks, source, reading) = (
            self.0.jobs.tasks.clone(),
            self.0.source.clone(),
            self.0.reading.clone(),
        );
        Arc::new(move || {
            if reading.swap(true, Ordering::SeqCst) {
                return;
            }
            let (source, reading) = (source.clone(), reading.clone());
            tasks.add(move || -> Done {
                // Before the reading: a change during it needs another one.
                reading.store(false, Ordering::SeqCst);
                let experiments = source.experiments();
                Box::new(move |app| app.experiments_read(experiments))
            });
        })
    }

    pub fn refresh(&self) {
        self.refresher()();
    }

    fn experiments_read(&self, read: bench::Result<Vec<Experiment>>) {
        let window = self.window();
        let home = window.global::<Home>();
        match read {
            Ok(experiments) => {
                self.0.data.borrow_mut().experiments = experiments;
                home.set_trouble("".into());
                self.kit().end_lasting("experiments");
            }
            // The home screen says it in its middle when there is nothing else to show.
            Err(trouble) => {
                if self.data(|d| !d.experiments.is_empty()) {
                    self.kit().show_lasting("experiments", &trouble);
                }
                home.set_trouble(trouble.into());
            }
        }
        home.set_loaded(true);
        self.0.cache.borrow_mut().forget_missing();
        self.read_running();
        self.draw();
    }

    /// Read by other work, which goes on with them at once.
    pub fn set_experiments(&self, experiments: Vec<Experiment>) {
        self.0.data.borrow_mut().experiments = experiments;
    }

    fn read_running(&self) {
        let running = self.0.source.running();
        let any = !running.is_empty();
        self.0.data.borrow_mut().running = running;
        if any && !self.0.second.running() {
            let app = self.clone();
            self.0
                .second
                .start(TimerMode::Repeated, Duration::from_secs(1), move || {
                    app.second()
                });
        } else if !any {
            self.0.second.stop();
        }
    }

    /// Each second while something runs.
    fn second(&self) {
        let before = self.data(|d| d.running.clone());
        self.read_running();
        if self.data(|d| d.running != before) {
            self.refresh();
        } else if self.screen() == Screen::Runs {
            runs::draw(self);
        }
    }

    /// Does what came back from other threads.
    pub(crate) fn pump_current() {
        let app = CURRENT.with_borrow(Clone::clone);
        if let Some(app) = app {
            while let Some(done) = app.0.jobs.next_done() {
                done(&app);
            }
        }
    }

    /// A benchmark is at work in the app of this thread.
    pub fn is_busy() -> bool {
        CURRENT.with_borrow(|app| {
            app.as_ref()
                .is_some_and(|app| !app.0.source.running().is_empty())
        })
    }

    /// `quit` of the app of this thread, for the tray.
    pub fn quit_current() {
        if let Some(app) = CURRENT.with_borrow(Clone::clone) {
            app.quit();
        }
    }

    /// Waits until nothing is left to do on other threads: for tests, which have no event loop.
    pub fn wait(&self) {
        while let Some(done) = self.0.jobs.wait_done() {
            done(self);
        }
    }

    // ---- Pictures ----

    /// Loads those that are not there yet, the first ones first, and forgets what was asked before.
    pub fn want(&self, pictures: Vec<Want>) {
        let cache = self.0.cache.borrow();
        self.0
            .jobs
            .want(pictures.into_iter().filter(|p| !cache.has(p)));
    }

    /// `None`: not there, or not yet.
    pub fn picture(&self, want: &Want) -> Option<Shown> {
        self.0.cache.borrow_mut().get(want)
    }

    pub(crate) fn picture_loaded(&self, want: Want, loaded: Option<Loaded>) {
        self.0.cache.borrow_mut().put(want, loaded);
        match self.screen() {
            Screen::Home => home::draw(self),
            Screen::New => new::draw_cases(self),
            Screen::Compare => compare::draw_tiles(self),
            Screen::Runs => runs::draw(self),
            _ => {}
        }
    }

    // ---- Screens ----

    pub fn go(&self, screen: Screen) {
        match screen {
            Screen::Home => self.refresh(),
            Screen::New => new::entered(self),
            _ => {}
        }
        self.0.screen.set(screen);
        self.draw();
        self.window().global::<Nav>().set_screen(screen);
    }

    /// Shows this experiment: its results, or its runs while there are none.
    pub fn open(&self, id: &str) {
        let has_results = self.data(|d| d.experiment(id).is_some_and(|e| Counts::of(e).done > 0));
        self.open_at(
            id,
            if has_results {
                Screen::Compare
            } else {
                Screen::Runs
            },
        );
    }

    pub fn open_at(&self, id: &str, screen: Screen) {
        if self.data(|d| d.open.as_deref() != Some(id)) {
            self.0.data.borrow_mut().open = Some(id.to_owned());
            compare::opened(self);
            runs::opened(self);
        }
        self.go(screen);
    }

    fn back(&self) {
        if self.screen() != Screen::Home && self.screen() != Screen::Settings {
            self.go(Screen::Home);
        }
    }

    /// Writes the open screen anew, in the models that are there.
    fn draw(&self) {
        self.draw_benchmark();
        match self.screen() {
            Screen::Home => home::redraw(self),
            Screen::New => new::draw(self),
            Screen::Compare => compare::draw(self),
            Screen::Runs => runs::redraw(self),
            Screen::Averages => averages::draw(self),
            Screen::Settings => {}
        }
    }

    fn draw_benchmark(&self) {
        let window = self.window();
        let benchmark = window.global::<Benchmark>();
        self.data(|data| {
            let Some(experiment) = data.opened() else {
                return;
            };
            let counts = Counts::of(experiment);
            let running = data.is_running(&experiment.id);
            benchmark.set_title(experiment.title.as_str().into());
            benchmark.set_sub(words::benchmark_line(experiment, running).into());
            benchmark.set_running(running);
            benchmark.set_unfinished(!counts.is_finished());
        });
    }

    // ---- What the user asks for ----

    /// A question before something that can't be undone.
    pub fn ask(
        &self,
        title: &str,
        text: &str,
        yes: &str,
        no: &str,
        answer: impl FnOnce(&App) + 'static,
    ) {
        let window = self.window();
        let question = window.global::<Question>();
        question.set_title(title.into());
        question.set_text(text.into());
        question.set_main(yes.into());
        question.set_cancel(no.into());
        self.0.question.replace(Some(Box::new(answer)));
        question.set_open(true);
    }

    pub fn start(&self, id: String) {
        let changed = self.refresher();
        self.work(
            move |source| source.start(&id, changed),
            |app, started| {
                if let Err(trouble) = started {
                    app.kit().error(&trouble);
                }
                app.refresh();
            },
        );
    }

    pub fn ask_to_stop(&self, id: String) {
        let building = self.data(|d| d.experiment(&id).map_or(0, |e| Counts::of(e).building));
        if building == 0 {
            return self.stop(id);
        }
        let text =
            "The builds at work are lost. They start again from the beginning when you continue.";
        self.ask(
            "Stop this benchmark?",
            text,
            "Stop",
            "Keep it running",
            move |app| app.stop(id),
        );
    }

    fn stop(&self, id: String) {
        self.work(move |source| source.stop(&id), |app, ()| app.refresh());
    }

    pub fn open_folder(&self, folder: PathBuf) {
        self.work(
            move |source| source.open_folder(&folder),
            |app, opened| {
                if let Err(trouble) = opened {
                    app.kit().error(&trouble);
                }
            },
        );
    }

    pub fn cases_dir(&self) -> PathBuf {
        self.0.source.cases_dir()
    }

    pub fn open_cases_folder(&self) {
        self.open_folder(self.cases_dir());
    }

    /// Reads the cases and versions for the screen of a new benchmark, and checks this version there.
    pub fn read_choices(&self, check: Option<String>) {
        self.work(
            |source| (source.cases(), source.versions()),
            move |app, (cases, versions)| {
                {
                    let mut data = app.0.data.borrow_mut();
                    for trouble in [
                        cases.map(|c| data.cases = c),
                        versions.map(|v| data.versions = v),
                    ] {
                        if let Err(trouble) = trouble {
                            app.kit().error(&trouble);
                        }
                    }
                }
                new::choices_read(app, check);
            },
        );
    }

    /// Ends the app, after a question when a benchmark is at work.
    pub fn quit(&self) {
        self.read_running();
        let running = self.data(|d| d.running.len());
        if running == 0 {
            return end();
        }
        let text =
            "The builds at work are lost. They start again from the beginning when you continue.";
        self.ask(
            "Quit while a benchmark runs?",
            text,
            "Quit",
            "Keep it running",
            |app| {
                app.work(|source| source.stop_all(), |_, ()| end());
            },
        );
    }
}

fn end() {
    // Without a loop there is nothing to end.
    let _ = slint::quit_event_loop();
}
