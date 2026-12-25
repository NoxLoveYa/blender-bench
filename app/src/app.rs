//! The state of the window: what was read, the screen that is open, and the way to the source.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use bench::{Case, Experiment, NewExperiment, Reviewer, Run, Version};
use nuk::Kit;
use slint::{ComponentHandle as _, Timer, TimerMode};

use crate::args::Args;
use crate::jobs::{Done, Jobs, Post, Tasks};
use crate::pictures::{Cache, Loaded, Shown, Want};
use crate::preferences::{Last, LastReviewer};
use crate::reviews;
use crate::screens::{compare, home, live, menu, new, rank, ranking, review, runs, version};
use crate::source::Source;
use crate::ui::{Answer, Benchmark, Home, MainWindow, Nav, Preferences, Question, Screen, Shell};
use crate::viewport::{self, Arrangement, Engine, Tell};
use crate::watch::{Damaged, News, Watch};
use crate::words;
use bench::figures::Counts;

/// What the buttons of a question do; "Cancel" does nothing.
type Answered = Box<dyn FnOnce(&App, Answer)>;
/// Opens another window, in a process of its own.
type Opener = Box<dyn Fn(&Args) -> bench::Result<()>>;

/// The words of a question before something that can't be undone.
#[derive(Default)]
pub struct Ask<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub main: &'a str,
    /// A third answer; "" for none.
    pub far: &'a str,
    pub cancel: &'a str,
}

const CUT_OFF: &str =
    "The builds at work are cut off. They go on where they were when you continue.";

/// What was read last.
#[derive(Default)]
pub struct Data {
    pub cases: Vec<Case>,
    pub versions: Vec<Version>,
    /// Of jobs at once on this PC; `None` until it is read.
    pub limit: Option<u32>,
    /// Newest first.
    pub experiments: Vec<Arc<Experiment>>,
    pub damaged: Vec<Damaged>,
    /// The ids of those at work, damaged ones too.
    pub running: Vec<String>,
    /// The ids of those that are being started or stopped.
    changing: Vec<String>,
    /// The ids of those that are being removed.
    removing: Vec<String>,
    /// The id of the open one.
    pub open: Option<String>,
}

impl Data {
    pub fn experiment(&self, id: &str) -> Option<&Experiment> {
        self.experiments.iter().map(|e| &**e).find(|e| e.id == id)
    }

    pub fn damaged(&self, id: &str) -> Option<&Damaged> {
        self.damaged.iter().find(|d| d.id == id)
    }

    pub fn opened(&self) -> Option<&Experiment> {
        self.experiment(self.open.as_deref()?)
    }

    /// The open one, unless nobody is to be told who made its results. Every screen that names them asks here.
    pub fn revealed(&self) -> Option<&Experiment> {
        self.opened().filter(|e| !e.hides_names())
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.running.iter().any(|r| r == id)
    }

    /// It is being started, stopped or removed.
    pub fn is_changing(&self, id: &str) -> bool {
        self.changing.iter().any(|c| c == id) || self.is_removing(id)
    }

    pub fn is_removing(&self, id: &str) -> bool {
        self.removing.iter().any(|r| r == id)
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
    watch: Arc<Mutex<Watch>>,
    /// The look of a second waits for its turn: no other one is needed.
    looking: Arc<AtomicBool>,
    /// Since the start.
    seconds: Cell<u32>,
    /// Nobody saw the window a second ago.
    unseen: Cell<bool>,
    second: Timer,
    question: RefCell<Option<Answered>>,
    opener: RefCell<Option<Opener>>,
    screen: Cell<Screen>,
    home: home::State,
    form: new::State,
    version: version::State,
    runs: runs::State,
    compare: compare::State,
    ranking: ranking::State,
    rank: rank::State,
    viewport: viewport::State,
    review: review::State,
    live: live::State,
    last_reviewer: LastReviewer,
    /// "first" when a new benchmark waits for the blind ranking of the user.
    last_first: Last,
    /// How much quality counts, in percent.
    last_quality: Last,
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
            watch: Arc::default(),
            looking: Arc::default(),
            seconds: Cell::default(),
            unseen: Cell::default(),
            second: Timer::default(),
            question: RefCell::default(),
            opener: RefCell::default(),
            screen: Cell::new(Screen::Home),
            home: home::State::default(),
            form: new::State::default(),
            version: version::State::default(),
            runs: runs::State::default(),
            compare: compare::State::default(),
            ranking: ranking::State::default(),
            rank: rank::State::default(),
            viewport: viewport::State::default(),
            review: review::State::default(),
            live: live::State::default(),
            last_reviewer: LastReviewer::default(),
            last_first: Last::default(),
            last_quality: Last::default(),
            menu: menu::State::default(),
        }));
        CURRENT.set(Some(app.clone()));
        app.connect(window);
        home::connect(&app);
        new::connect(&app);
        version::connect(&app);
        runs::connect(&app);
        compare::connect(&app);
        ranking::connect(&app);
        rank::connect(&app);
        viewport::connect(&app);
        review::connect(&app);
        live::connect(&app);
        menu::connect(&app);
        app.refresh();
        let this = app.clone();
        let second = Duration::from_secs(1);
        app.0
            .second
            .start(TimerMode::Repeated, second, move || this.second());
        app
    }

    fn connect(&self, window: &MainWindow) {
        let app = self.clone();
        window.global::<Nav>().on_go(move |screen| app.go(screen));
        let app = self.clone();
        window
            .global::<Nav>()
            .on_new_window(move || app.open_this_in_a_window());
        let shell = window.global::<Shell>();
        let app = self.clone();
        shell.on_back(move || app.back());
        let app = self.clone();
        shell.on_escape(move || app.back());

        let app = self.clone();
        window.global::<Question>().on_answered(move |answer| {
            app.window().global::<Question>().set_open(false);
            let answered = app.0.question.take();
            if let Some(answered) = answered.filter(|_| answer != Answer::Cancel) {
                answered(&app, answer);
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
                app.start(id, SystemTime::now());
            }
        });
        let app = self.clone();
        benchmark.on_again_asked(move || {
            if let Some(run) = app.first_lost() {
                app.ask_to_build_again(run);
            }
        });
        let app = self.clone();
        benchmark.on_leave_asked(move || {
            if let Some(run) = app.first_lost() {
                app.ask_to_leave_out(run);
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

    pub fn ranking(&self) -> &ranking::State {
        &self.0.ranking
    }

    pub fn rank(&self) -> &rank::State {
        &self.0.rank
    }

    pub fn viewport(&self) -> &viewport::State {
        &self.0.viewport
    }

    pub fn review(&self) -> &review::State {
        &self.0.review
    }

    pub fn live(&self) -> &live::State {
        &self.0.live
    }

    pub fn last_reviewer(&self) -> &LastReviewer {
        &self.0.last_reviewer
    }

    pub fn last_first(&self) -> &Last {
        &self.0.last_first
    }

    pub fn last_quality(&self) -> &Last {
        &self.0.last_quality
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
        self.work_on(&self.0.jobs.tasks, work, then);
    }

    /// As `work`, for the reads of the builds at work, which wait for each other only.
    pub fn read_live<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn Source) -> T + Send + 'static,
        then: impl FnOnce(&App, T) + Send + 'static,
    ) {
        self.work_on(&self.0.jobs.live, work, then);
    }

    /// As `work`, for what reads the model of a finished build or waits until the viewer lets it go: nothing that
    /// controls a benchmark waits for a model file.
    pub(crate) fn work_on_models<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn Source) -> T + Send + 'static,
        then: impl FnOnce(&App, T) + Send + 'static,
    ) {
        self.work_on(&self.0.jobs.models, work, then);
    }

    /// For threads that are not of the app, such as the one that draws the models.
    pub(crate) fn post(&self) -> Post {
        self.0.jobs.post.clone()
    }

    fn work_on<T: Send + 'static>(
        &self,
        tasks: &Tasks,
        work: impl FnOnce(&dyn Source) -> T + Send + 'static,
        then: impl FnOnce(&App, T) + Send + 'static,
    ) {
        let source = self.0.source.clone();
        tasks.add(move || -> Done {
            let answer = work(&*source);
            Box::new(move |app: &App| then(app, answer))
        });
    }

    /// Looks at every benchmark on disk, after `work`, and goes on with `then` when the window shows what is new. All
    /// looks are made on one thread, so none brings back what an earlier one saw.
    pub fn look_after<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn Source) -> T + Send + 'static,
        then: impl FnOnce(&App, T) + Send + 'static,
    ) {
        let watch = self.0.watch.clone();
        self.work_on(
            &self.0.jobs.looks,
            move |source| (work(source), look(&watch, source, true)),
            |app, (answer, news)| {
                app.show(news);
                then(app, answer);
            },
        );
    }

    pub fn refresh(&self) {
        self.look_after(|_| (), |_, ()| ());
    }

    /// Each second: agents and other windows change the store too. A window nobody sees leaves the disk alone.
    fn second(&self) {
        let window = self.window();
        let unseen = !window.window().is_visible() || window.window().is_minimized();
        let was_unseen = self.0.unseen.replace(unseen);
        if unseen {
            // No page is open then.
            self.allow_converting(false);
            return;
        }
        if was_unseen {
            return self.refresh();
        }
        if !self.0.looking.swap(true, Ordering::SeqCst) {
            let (watch, looking) = (self.0.watch.clone(), self.0.looking.clone());
            self.work_on(
                &self.0.jobs.looks,
                move |source| {
                    looking.store(false, Ordering::SeqCst);
                    look(&watch, source, false)
                },
                |app, news| app.show(news),
            );
        }
        let seconds = self.0.seconds.get().wrapping_add(1);
        self.0.seconds.set(seconds);
        live::look(self);
        live::draw(self);
        match self.screen() {
            // The time of a build at work runs.
            Screen::Runs if self.data(|d| d.open.as_deref().is_some_and(|id| d.is_running(id))) => {
                runs::draw(self);
            }
            // So does that of a review.
            Screen::Ranking
                if self.data(|d| d.open.as_deref().is_some_and(|id| d.is_running(id))) =>
            {
                ranking::draw(self);
            }
            // "5 min ago"
            Screen::Home if seconds.is_multiple_of(60) => home::draw(self),
            _ => {}
        }
    }

    /// Writes what a look brought, and only that: what is open, chosen and scrolled stays.
    fn show(&self, news: Option<bench::Result<News>>) {
        let window = self.window();
        let home = window.global::<Home>();
        let news = match news {
            None => return,
            // The home screen says it in its middle when there is nothing else to show.
            Some(Err(trouble)) => {
                if self.data(|d| !d.experiments.is_empty() || !d.damaged.is_empty()) {
                    self.kit().show_lasting("experiments", &trouble);
                }
                home.set_trouble(trouble.into());
                home.set_loaded(true);
                return;
            }
            Some(Ok(news)) => news,
        };
        home.set_trouble("".into());
        self.kit().end_lasting("experiments");
        let opened = || {
            self.data(|d| {
                let id = d.open.as_deref()?;
                let experiment = d.experiments.iter().find(|e| e.id == id)?;
                Some((experiment.clone(), d.is_running(id)))
            })
        };
        let before = opened();
        {
            let mut data = self.0.data.borrow_mut();
            // The list leaves out which build it is of: that may be hidden.
            for damaged in news.damaged.iter().filter(|d| !data.damaged.contains(d)) {
                eprintln!("{}: {}", damaged.id, damaged.error);
            }
            data.experiments = news.experiments;
            data.damaged = news.damaged;
            data.running = news.running;
        }
        home.set_loaded(true);
        self.0.cache.borrow_mut().forget_missing();
        runs::refreshed(self);
        let now = opened();
        let is_same = match (&before, &now) {
            (Some(a), Some(b)) => Arc::ptr_eq(&a.0, &b.0) && a.1 == b.1,
            (None, None) => true,
            _ => false,
        };
        if let (Some((gone, _)), None) = (&before, &now) {
            self.close(gone);
        } else if self.screen() == Screen::Home || !is_same {
            self.draw();
        }
    }

    /// Somebody deleted the open benchmark, or its files are damaged.
    fn close(&self, gone: &Experiment) {
        let (title, is_damaged) = (&gone.title, self.data(|d| d.damaged(&gone.id).is_some()));
        self.window().global::<crate::ui::Details>().set_open(false);
        // What was written is kept, also when it can't be saved now.
        let has_notes = if is_damaged {
            rank::left(self);
            false
        } else {
            rank::gone(self)
        };
        self.0.data.borrow_mut().open = None;
        if shows_one(self.screen()) {
            self.go(Screen::Home);
            if is_damaged {
                let id = &gone.id;
                self.kit().error(&format!(
                    "The files of \"{title}\" are damaged. The list has it as {id}."
                ));
            } else {
                let notes = if has_notes {
                    " This window keeps your last notes, in case it comes back."
                } else {
                    ""
                };
                self.kit()
                    .toast(&format!("\"{title}\" is not there any more.{notes}"));
            }
        } else {
            // The list has it still.
            self.draw();
        }
    }

    /// Does what came back from other threads.
    pub(crate) fn pump_current() {
        if let Some(app) = Self::current() {
            while let Some(done) = app.0.jobs.next_done() {
                done(&app);
            }
        }
    }

    /// The app of this thread, for the tray.
    pub fn current() -> Option<App> {
        CURRENT.with_borrow(Clone::clone)
    }

    /// Waits until nothing is left to do on other threads: for tests, which have no event loop.
    pub fn wait(&self) {
        while let Some(done) = self.0.jobs.wait_done() {
            done(self);
        }
    }

    /// Before the process ends: what the user asked a benchmark to do is still done, and what they wrote is saved.
    pub fn finish(&self) {
        rank::left(self);
        while self.data(|d| !d.changing.is_empty() || !d.removing.is_empty())
            || rank::is_saving(self)
        {
            let Some(done) = self.0.jobs.wait_done() else {
                break;
            };
            done(self);
        }
        // No copy of a model stays behind, wherever it is now.
        self.0.source.finish();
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
            Screen::Ranking => ranking::draw(self),
            Screen::Rank => rank::draw_tiles(self),
            Screen::Settings => {}
        }
        if viewport::arrangement(self).is_some() {
            viewport::draw(self);
        }
        runs::redraw_details(self);
    }

    /// How models are drawn in 3D: `start` runs when the first one shows. Without it flat pictures show.
    pub fn draw_models_with(&self, start: impl Fn(Tell) -> Arc<dyn Engine> + 'static) {
        self.0.viewport.draw_with(start);
    }

    /// The camera of the viewports moved, or a flat picture stands in for a model.
    pub(crate) fn camera_moved(&self) {
        match viewport::arrangement(self) {
            Some(Arrangement::Rank(_)) => rank::camera_moved(self),
            Some(Arrangement::Compare) => compare::camera_moved(self),
            Some(Arrangement::Live { .. }) => live::load(self),
            None => {}
        }
    }

    // ---- Screens ----

    pub fn go(&self, screen: Screen) {
        if self.screen() == Screen::Rank && screen != Screen::Rank {
            rank::left(self);
        }
        match screen {
            Screen::Home => self.refresh(),
            Screen::New => new::entered(self),
            Screen::Settings => self.read_skills_repo(),
            _ => {}
        }
        self.0.screen.set(screen);
        self.draw();
        self.window().global::<Nav>().set_screen(screen);
    }

    /// Shows this experiment: its results, or its runs while there are none. One that waits for a blind ranking opens
    /// with that.
    pub fn open(&self, id: &str) {
        let screen = self.data(|d| match d.experiment(id) {
            Some(e) if e.hides_names() && rank::is_ready(e) => Screen::Rank,
            Some(e) if Counts::of(e).done > 0 => Screen::Compare,
            _ => Screen::Runs,
        });
        self.open_at(id, screen);
    }

    pub fn open_at(&self, id: &str, screen: Screen) {
        if self.data(|d| d.experiment(id).is_none()) {
            let why = self.data(|d| words::not_open(d.damaged(id)));
            return self.kit().error(&why);
        }
        if self.data(|d| d.open.as_deref() != Some(id)) {
            self.0.data.borrow_mut().open = Some(id.to_owned());
            compare::opened(self);
            runs::opened(self);
            ranking::opened(self);
            self.data(|d| viewport::opened(self, d.opened()));
            rank::opened(self);
            live::opened(self);
        }
        self.go(screen);
    }

    /// What a window of its own was started for, before it shows.
    pub fn open_asked(&self, id: &str, screen: Option<Screen>) {
        while !self.window().global::<Home>().get_loaded() {
            let Some(done) = self.0.jobs.wait_done() else {
                break;
            };
            done(self);
        }
        if self.data(|d| d.damaged(id).is_some()) {
            let why = self.data(|d| words::not_open(d.damaged(id)));
            self.kit().error(&why);
        } else if self.data(|d| d.experiment(id).is_none()) {
            self.kit()
                .error(&format!("There is no benchmark with the id \"{id}\"."));
        } else if let Some(screen) = screen {
            self.open_at(id, screen);
        } else {
            self.open(id);
        }
    }

    /// How another window is opened. Without it there is no other.
    pub fn on_new_window(&self, open: impl Fn(&Args) -> bench::Result<()> + 'static) {
        self.0.opener.replace(Some(Box::new(open)));
    }

    /// Opens another window with this benchmark, or with the list.
    pub fn open_window(&self, benchmark: Option<String>, screen: Option<Screen>) {
        let args = Args {
            window: true,
            benchmark,
            screen,
            ..Args::default()
        };
        if let Some(Err(trouble)) = self.0.opener.borrow().as_ref().map(|open| open(&args)) {
            self.kit()
                .error(&format!("The window did not open: {trouble}"));
        }
    }

    /// Another window with what this one shows.
    pub fn open_this_in_a_window(&self) {
        let screen = self.screen();
        let shows_one = shows_one(screen);
        let open = self.data(|d| d.open.clone()).filter(|_| shows_one);
        self.open_window(open, shows_one.then_some(screen));
    }

    fn back(&self) {
        match self.screen() {
            Screen::Home | Screen::Settings => {}
            // Its other screens tell nothing while it is hidden.
            Screen::Rank if self.data(|d| d.revealed().is_some()) => self.go(Screen::Ranking),
            _ => self.go(Screen::Home),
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
            Screen::Ranking => ranking::redraw(self),
            Screen::Rank => rank::redraw(self),
            Screen::Settings => {}
        }
        if live::shows(self) {
            // The screen it stands for asked for its own pictures.
            live::load(self);
        }
        // Those of a screen that is gone hold none of their files any more.
        let is_there = match viewport::arrangement(self) {
            None => true,
            Some(Arrangement::Live { .. }) => live::shows(self),
            Some(Arrangement::Rank(_)) => self.screen() == Screen::Rank,
            Some(Arrangement::Compare) => {
                self.screen() == Screen::Compare && self.data(|d| d.revealed().is_some())
            }
        };
        if !is_there {
            viewport::left(self);
        }
        live::look(self);
    }

    fn draw_benchmark(&self) {
        let window = self.window();
        let benchmark = window.global::<Benchmark>();
        self.data(|data| {
            let Some(experiment) = data.opened() else {
                return;
            };
            let running = data.is_running(&experiment.id);
            benchmark.set_title(experiment.title.as_str().into());
            benchmark.set_sub(words::benchmark_line(experiment, running).into());
            benchmark.set_running(running);
            benchmark.set_changing(data.is_changing(&experiment.id));
            benchmark.set_unfinished(reviews::can_continue(experiment));
            benchmark.set_built(Counts::of(experiment).is_finished());
            benchmark.set_again(!running && reviews::lost(experiment) > 0);
            benchmark.set_reviewed(reviews::newest(experiment).is_some());
            rank::draw_hidden(self, experiment);
        });
        live::draw(self);
    }

    // ---- What the user asks for ----

    /// A choice for the next time, also in other windows.
    pub fn remember(&self, last: &Last, text: &str) {
        if let Err(e) = last.set(text) {
            self.kit()
                .error(&format!("Your choice was not saved for the next time: {e}"));
        }
    }

    pub fn ask(&self, words: &Ask, answered: impl FnOnce(&App, Answer) + 'static) {
        let window = self.window();
        let question = window.global::<Question>();
        question.set_title(words.title.into());
        question.set_text(words.text.into());
        question.set_main(words.main.into());
        question.set_far(words.far.into());
        question.set_cancel(words.cancel.into());
        self.0.question.replace(Some(Box::new(answered)));
        question.set_open(true);
    }

    /// `asked` is the moment of the click, not the one at which a thread gets to it: a stop that came between wins.
    pub fn start(&self, id: String, asked: SystemTime) {
        self.change(id, words::NOT_CONTINUED, move |source, id| {
            source.start(id, asked)
        });
    }

    /// The one that stands for all while nothing tells them apart.
    fn first_lost(&self) -> Option<String> {
        self.data(|d| {
            let mut runs = d.opened()?.runs.iter();
            let lost = runs.find(|r| reviews::is_lost(&r.outcome))?;
            Some(lost.id.clone())
        })
    }

    /// This run of the open benchmark, which is lost or was cut.
    pub fn ask_to_build_again(&self, run: String) {
        self.ask_to_give_up(
            run,
            ["Build it again?", "Build again"],
            words::build_again,
            words::NOT_BUILT_AGAIN,
            |source, id, run, asked| source.build_again(id, run, asked),
        );
    }

    /// The other way out of such a run.
    pub fn ask_to_leave_out(&self, run: String) {
        self.ask_to_give_up(
            run,
            ["Leave it out?", "Leave it out"],
            words::leave_out,
            words::NOT_LEFT_OUT,
            |source, id, run, _| source.leave_out(id, run),
        );
    }

    fn ask_to_give_up(
        &self,
        run: String,
        [title, main]: [&str; 2],
        text: fn(&Experiment, &Run) -> String,
        failed: &'static str,
        act: fn(&dyn Source, &str, &str, SystemTime) -> bench::Result<()>,
    ) {
        let Some((id, text)) = self.data(|d| {
            let experiment = d.opened()?;
            let run = experiment.runs.iter().find(|r| r.id == run)?;
            Some((experiment.id.clone(), text(experiment, run)))
        }) else {
            return;
        };
        let ask = Ask {
            title,
            text: &text,
            main,
            cancel: "Cancel",
            ..Ask::default()
        };
        self.ask(&ask, move |app, _| {
            let asked = SystemTime::now();
            app.change(id, failed, move |source, id| act(source, id, &run, asked));
        });
    }

    fn stop(&self, id: String) {
        // Not once it has stopped: see also `live::look`.
        if self.data(|d| d.open.as_deref() == Some(&id)) {
            self.allow_converting(false);
        }
        self.change(id, words::NOT_STOPPED, |source, id| source.stop(id));
    }

    /// Of the open benchmark, and shows how it goes.
    pub fn ask_for_review(&self, reviewer: Reviewer) {
        let Some(id) = self.data(|d| d.open.clone()) else {
            return;
        };
        let asked = SystemTime::now();
        self.go(Screen::Ranking);
        self.change(id, words::NOT_REVIEWED, move |source, id| {
            source.review(id, &reviewer, asked).map(drop)
        });
    }

    /// What went wrong with this benchmark. The engine names runs and versions, so while those are hidden, or may be,
    /// `anonymous` is told and only `stderr` has the rest.
    pub fn told(&self, id: &str, trouble: String, anonymous: &str) -> String {
        if self.data(|d| d.experiment(id).is_some_and(|e| !e.hides_names())) {
            return trouble;
        }
        eprintln!("{id}: {trouble}");
        anonymous.into()
    }

    /// Its button rests until the window shows what came of it. `failed`: what is told of a failure while the names
    /// are hidden.
    fn change(
        &self,
        id: String,
        failed: &'static str,
        change: impl FnOnce(&dyn Source, &str) -> bench::Result<()> + Send + 'static,
    ) {
        self.0.data.borrow_mut().changing.push(id.clone());
        self.draw_buttons();
        self.work(
            move |source| (change(source, &id), id),
            move |app, (changed, id)| {
                if let Err(trouble) = changed {
                    app.kit().error(&app.told(&id, trouble, failed));
                }
                app.look_after(
                    |_| id,
                    |app, id| {
                        app.0.data.borrow_mut().changing.retain(|c| *c != id);
                        app.draw_buttons();
                    },
                );
            },
        );
    }

    /// Of the open benchmark and of open details, and those on the rows of the list.
    fn draw_buttons(&self) {
        self.draw_benchmark();
        runs::redraw_details(self);
        if self.screen() == Screen::Home {
            home::draw(self);
        }
    }

    /// Makes a benchmark; `then` finds it among the others.
    pub fn create(
        &self,
        new: NewExperiment,
        then: impl FnOnce(&App, bench::Result<String>) + Send + 'static,
    ) {
        self.look_after(move |source| source.create(&new), then);
    }

    /// Asks first when builds would be cut off, or when it is somebody else's. Of a damaged one neither is known.
    pub fn ask_to_stop(&self, id: String) {
        let text = if self.data(|d| d.damaged(&id).is_some()) {
            "Its files are damaged, so it does not show who started it or what is at work. Builds at work are cut off, and nothing goes on until the files are repaired.".into()
        } else {
            let Some((by, building)) = self.data(|d| {
                let experiment = d.experiment(&id)?;
                Some((experiment.by.clone(), Counts::of(experiment).building))
            }) else {
                return;
            };
            if by.is_empty() && building == 0 {
                return self.stop(id);
            }
            let cut_off = if building > 0 { CUT_OFF } else { "" };
            let whose = if by.is_empty() {
                String::new()
            } else {
                format!("It is not yours: it was started by {by}. ")
            };
            format!("{whose}{cut_off}")
        };
        let ask = Ask {
            title: "Stop this benchmark?",
            text: text.trim(),
            main: "Stop",
            cancel: "Keep it running",
            ..Ask::default()
        };
        self.ask(&ask, move |app, _| app.stop(id));
    }

    /// Its bin and its menu offer this only while nothing works on it and nothing is being done to it.
    pub fn ask_to_remove(&self, id: String) {
        let Some((title, finished)) = self.data(|d| {
            if d.is_running(&id) || d.is_changing(&id) {
                return None;
            }
            match d.experiment(&id) {
                Some(e) => Some((e.title.clone(), Counts::of(e).is_finished())),
                // Of a damaged one the builds are not known, and none can go on.
                None => d.damaged(&id).map(|damaged| (damaged.id.clone(), true)),
            }
        }) else {
            return;
        };
        // The kit gives Enter and the focus to the main button: that is the one that keeps it.
        let ask = Ask {
            title: &format!("Remove \"{title}\"?"),
            text: &words::remove(finished),
            main: "Cancel",
            far: "Remove",
            ..Ask::default()
        };
        self.ask(&ask, move |app, answer| {
            if answer == Answer::Far {
                app.remove(id);
            }
        });
    }

    fn remove(&self, id: String) {
        // A second click came before the first one was drawn.
        if self.data(|d| d.is_changing(&id)) {
            return;
        }
        let row = home::row_of(self, &id);
        let is_open = self.data(|d| d.open.as_deref() == Some(&*id));
        self.0.data.borrow_mut().removing.push(id.clone());
        if is_open && shows_one(self.screen()) {
            self.window().global::<crate::ui::Details>().set_open(false);
            // What is written is saved now, before the removal: both wait on the thread of the looks.
            self.go(Screen::Home);
        } else {
            self.draw_buttons();
        }
        // It is not missed as one that somebody else took away.
        if is_open {
            self.0.data.borrow_mut().open = None;
        }
        // On the thread of the looks, so that none reads it half gone and every save of it has ended.
        let engine = self.0.viewport.engine();
        self.look_after(
            move |source| {
                let folder = source.folder(&id);
                // A model that is being read would hold its file.
                if let Some(engine) = engine {
                    engine.forget(&folder);
                }
                (source.remove_experiment(&id), folder, id)
            },
            move |app, (removed, folder, id)| {
                app.0.data.borrow_mut().removing.retain(|r| *r != id);
                let is_listed =
                    app.data(|d| d.experiment(&id).is_some() || d.damaged(&id).is_some());
                if !is_listed {
                    rank::forget(app, &id);
                    app.0.cache.borrow_mut().forget_under(&folder);
                }
                // The engine names no version in these, so they are told as they are, blind or not.
                if let Err(trouble) = removed {
                    app.kit().error(&trouble);
                }
                app.draw_buttons();
                if app.screen() == Screen::Home && !app.window().global::<Question>().get_open() {
                    home::focus(app, row);
                }
            },
        );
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

    /// Reads the disk: for what opens, not for each redraw.
    pub fn may_give_up(&self, run: &Run) -> bool {
        self.0.source.may_give_up(run)
    }

    pub fn allow_converting(&self, allowed: bool) {
        self.0.source.allow_converting(allowed);
    }

    pub fn cases_dir(&self) -> PathBuf {
        self.0.source.cases_dir()
    }

    pub fn open_cases_folder(&self) {
        self.open_folder(self.cases_dir());
    }

    fn read_skills_repo(&self) {
        self.work(
            |source| source.skills_repo(),
            |app, repo| {
                let line = match repo {
                    Ok(repo) => format!("New benchmarks copy them from {}", repo.display()),
                    Err(trouble) => trouble,
                };
                let window = app.window();
                window
                    .global::<Preferences>()
                    .set_skills_repo(line.as_str().into());
            },
        );
    }

    pub fn set_skills_repo(&self, repo: PathBuf) {
        self.work(
            move |source| source.set_skills_repo(&repo),
            |app, saved| {
                if let Err(trouble) = saved {
                    app.kit().error(&trouble);
                }
                app.read_skills_repo();
            },
        );
    }

    /// Reads the cases, versions and limit for the screen of a new benchmark, and checks this version there.
    pub fn read_choices(&self, check: Option<String>) {
        self.work(
            |source| (source.cases(), source.versions(), source.limit()),
            move |app, (cases, versions, limit)| {
                {
                    let mut data = app.0.data.borrow_mut();
                    data.limit = Some(limit);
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

    /// A window of its own is to close: false while its last texts are on their way, or are lost if it does. Then it closes
    /// by itself, or asks.
    pub fn may_close(&self) -> bool {
        rank::left(self);
        if !rank::is_saving(self) && !rank::has_lost(self) {
            return true;
        }
        // After the save.
        self.look_after(
            |_| (),
            |app, ()| {
                if rank::has_lost(app) {
                    app.ask_to_lose("Close");
                } else {
                    end();
                }
            },
        );
        false
    }

    /// Before notes that could not be saved are gone. `main`: "Quit" or "Close".
    fn ask_to_lose(&self, main: &str) {
        // It read the ranking away.
        self.draw();
        let ask = Ask {
            title: &format!("{main} without saving your notes?"),
            text: if rank::has_unsaved(self) {
                "The last changes of your ranking and notes could not be saved."
            } else {
                "Another window changed the same grade or text, and you have not chosen. Yours is not saved."
            },
            main,
            cancel: "Cancel",
            ..Ask::default()
        };
        self.ask(&ask, |_, _| end());
    }

    /// Ends the app. While benchmarks run it asks what becomes of them; `show` brings the window up for that.
    pub fn quit(&self, show: impl FnOnce(&MainWindow) + Send + 'static) {
        // Its save is on its way before the look below.
        rank::left(self);
        self.look_after(
            |_| (),
            move |app, ()| {
                let owners = app.data(|d| {
                    // Of a damaged one it is not known: it counts, and nobody is named.
                    let owner = |id: &String| d.experiment(id).map(|e| e.by.clone());
                    let running = d.running.iter();
                    running
                        .map(|id| owner(id).unwrap_or_default())
                        .collect::<Vec<_>>()
                });
                let has_lost = rank::has_lost(app);
                if owners.is_empty() && !has_lost {
                    return end();
                }
                show(&app.window());
                if has_lost {
                    return app.ask_to_lose("Quit");
                }
                // It read the ranking away.
                app.draw();
                let one = owners.len() == 1;
                let ask = Ask {
                    title: if one {
                        "Quit while a benchmark runs?"
                    } else {
                        "Quit while benchmarks run?"
                    },
                    text: &words::quit(&owners),
                    main: if one {
                        "Quit, keep it running"
                    } else {
                        "Quit, keep them running"
                    },
                    far: if one {
                        "Stop it and quit"
                    } else {
                        "Stop them and quit"
                    },
                    cancel: "Cancel",
                };
                app.ask(&ask, |app, answer| match answer {
                    Answer::Far => app.stop_all_and_end(),
                    _ => end(),
                });
            },
        );
    }

    fn stop_all_and_end(&self) {
        self.kit().toast("Stopping before the app ends");
        let running = self.data(|d| d.running.clone());
        self.work(
            move |source| {
                let failed = |id: String| Some((source.stop(&id).err()?, id));
                // Each of them, also after one that did not stop.
                running.into_iter().filter_map(failed).collect::<Vec<_>>()
            },
            |app, failed| {
                let Some((trouble, id)) = failed.into_iter().next() else {
                    return end();
                };
                app.kit().error(&app.told(&id, trouble, words::NOT_STOPPED));
                app.refresh();
            },
        );
    }
}

fn look(watch: &Mutex<Watch>, source: &dyn Source, all: bool) -> Option<bench::Result<News>> {
    let mut watch = watch.lock().unwrap_or_else(|e| e.into_inner());
    watch.look(source, all)
}

/// It is about the open benchmark.
fn shows_one(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Compare | Screen::Runs | Screen::Ranking | Screen::Rank
    )
}

fn end() {
    // Without a loop there is nothing to end.
    let _ = slint::quit_event_loop();
}
