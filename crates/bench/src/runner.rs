//! An experiment at work: `parallel` builds at once, then the pictures one at a time, then the reviews.

mod build;
mod photograph;
mod recover;
mod review;
mod session;
mod stagger;

use std::collections::VecDeque;
use std::fs::{File, TryLockError};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::files::{at, write_json};
use crate::places::Place;
use crate::store::check_id;
use crate::{Experiment, Outcome, Provider, Result, Run, Runner, State, Store, freeze, worker};

/// The name of every thread of a runner.
pub const THREAD: &str = "bench-runner";

/// Why a run waits while the places of the PC are all taken.
const NO_PLACE: &str = "Waits for a free place";
const STOPPED: &str = "Stopped";
/// Why a run waits while another of its version has started and not yet answered.
const SAME_VERSION: &str = "Waits for the first answer of another build of its version";
/// How often the stop file and a taken place are looked at again.
const LOOK: Duration = Duration::from_millis(200);
/// How long the end of a build is tried to be written.
const LAST_WRITE: Duration = Duration::from_secs(5);

type Changed = Box<dyn Fn() + Send + Sync>;

/// Why a runner is started.
#[derive(Clone, Copy)]
pub enum Start {
    /// `Store::start`: also takes up what was stopped or halted.
    Continue,
    /// A review was asked for: older ones that wait for a reason go on waiting.
    Review,
}

/// What the threads of one runner share.
struct Work {
    store: Store,
    experiment: Experiment,
    changed: Changed,
    stop: Arc<AtomicBool>,
    /// Per provider: no more builds of its models start, after something that is not the model's fault.
    halted: [AtomicBool; 2],
    /// A state did not get to disk: no new session of either provider starts, as its end might not be kept.
    unwritable: AtomicBool,
    queue: Mutex<VecDeque<Run>>,
    stagger: stagger::Stagger,
}

impl Work {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn queue(&self) -> MutexGuard<'_, VecDeque<Run>> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn provider(&self, run: &Run) -> Provider {
        let version = self
            .experiment
            .versions
            .iter()
            .find(|v| v.id == run.version);
        // A version without one fails in its build, which says why.
        version
            .and_then(|v| Provider::of(&v.model))
            .unwrap_or(Provider::Claude)
    }

    fn halt(&self, provider: Provider) {
        self.halted[provider as usize].store(true, Ordering::SeqCst);
    }

    fn halted(&self, provider: Provider) -> bool {
        self.unwritable.load(Ordering::SeqCst)
            || self.halted[provider as usize].load(Ordering::SeqCst)
    }

    /// The next run whose provider is not halted.
    fn next_run(&self) -> Option<Run> {
        let mut queue = self.queue();
        let at = queue
            .iter()
            .position(|run| !self.halted(self.provider(run)))?;
        queue.remove(at)
    }

    fn save(&self, run: &Run, outcome: &Outcome) -> Result<()> {
        self.saved(write_json(&run.dir.join("outcome.json"), outcome))
    }

    /// `save` for the end of a build, tried for a few seconds: a scanner or a sync tool can hold the file that long.
    fn save_end(&self, run: &Run, outcome: &Outcome) -> Result<()> {
        let end = Instant::now() + LAST_WRITE;
        loop {
            let written = write_json(&run.dir.join("outcome.json"), outcome);
            if written.is_ok() || Instant::now() >= end {
                return self.saved(written);
            }
            thread::sleep(LOOK);
        }
    }

    fn saved(&self, written: Result<()>) -> Result<()> {
        if let Err(e) = &written {
            eprintln!("{e}");
            self.unwritable.store(true, Ordering::SeqCst);
        }
        (self.changed)();
        written
    }

    /// Waits for a place among the jobs of the whole PC; `waits` saves why the job waits. None: a stop or
    /// `give_up` ended the wait.
    fn place(
        &self,
        take: fn() -> Result<Option<Place>>,
        give_up: impl Fn() -> bool,
        waits: impl FnMut(&str),
    ) -> Result<Option<Place>> {
        self.wait_for(take, NO_PLACE, give_up, waits)
    }

    /// Waits until the build that went first has answered, so that this one reads from the cache what that one wrote
    /// there. False: a stop or a halt ended the wait.
    fn follow(&self, first: &stagger::First, provider: Provider, waits: impl FnMut(&str)) -> bool {
        let answered = || Ok(first.answered().then_some(()));
        let halted = || self.halted(provider);
        matches!(
            self.wait_for(answered, SAME_VERSION, halted, waits),
            Ok(Some(()))
        )
    }

    fn wait_for<T>(
        &self,
        mut take: impl FnMut() -> Result<Option<T>>,
        why: &str,
        give_up: impl Fn() -> bool,
        mut waits: impl FnMut(&str),
    ) -> Result<Option<T>> {
        let mut said = false;
        loop {
            if self.stopped() || give_up() {
                waits(if self.stopped() { STOPPED } else { "" });
                return Ok(None);
            }
            if let Some(got) = take()? {
                return Ok(Some(got));
            }
            if !said {
                waits(why);
                said = true;
            }
            thread::sleep(LOOK);
        }
    }
}

/// `ready` is called once all is checked and recovered and before any work; its error ends here.
pub fn start(
    store: Store,
    id: &str,
    changed: Changed,
    why: Start,
    ready: impl FnOnce() -> Result<()>,
) -> Result<Runner> {
    check_id(id)?;
    // Held while this runner lives: so a `Building` on disk is from a crash when we get it.
    let folder = store.experiment_dir(id);
    let lock_file = folder.join(worker::LOCK);
    let held = lock(&lock_file)?;
    let mut experiment = store.experiment(id)?;
    freeze::check_frozen(&experiment)?;
    for run in &mut experiment.runs {
        recover::recover(&experiment.versions, run)?;
    }
    for review in &mut experiment.reviews {
        review::recover(&folder, review, why)?;
    }
    ready()?;
    // Set from the outset by a stop that is there: no session may begin before the watcher looks.
    let stop_file = folder.join(worker::STOP);
    let stop = Arc::new(AtomicBool::new(stop_file.exists()));
    let running = Arc::new(AtomicBool::new(true));
    let queue = experiment
        .runs
        .iter()
        .filter(|r| r.outcome.state == State::Waiting && !r.outcome.lost)
        .cloned()
        .collect();
    let work = Work {
        store,
        experiment,
        changed,
        stop: stop.clone(),
        halted: Default::default(),
        unwritable: AtomicBool::new(false),
        queue: Mutex::new(queue),
        stagger: Default::default(),
    };
    let done = running.clone();
    let (asked, busy) = (stop.clone(), running.clone());
    // `Store::stop` of any process.
    thread::Builder::new()
        .spawn(move || {
            while busy.load(Ordering::SeqCst) {
                if stop_file.exists() {
                    asked.store(true, Ordering::SeqCst);
                    break;
                }
                thread::sleep(LOOK);
            }
        })
        .map_err(|e| format!("no thread: {e}"))?;
    let thread = thread::Builder::new()
        .name(THREAD.into())
        .spawn(move || {
            run(&work);
            let mut held = Some(held);
            let mut tried = Vec::new();
            loop {
                // A review is a paid session too.
                let unwritable = || work.unwritable.load(Ordering::SeqCst);
                if !unwritable() {
                    review::reviews(&work, &mut tried);
                }
                drop(held.take());
                // A review asked for while this one ended: who asked saw the lock held and started nothing.
                if work.stopped() || unwritable() || !review::waits(&work, &tried) {
                    break;
                }
                match lock(&lock_file) {
                    Ok(again) => held = Some(again),
                    Err(_) => break,
                }
            }
            done.store(false, Ordering::SeqCst);
            (work.changed)();
        })
        .map_err(|e| format!("no thread: {e}"))?;
    Ok(Runner {
        stop,
        thread: Mutex::new(Some(thread)),
    })
}

/// Removes what the session of a lost or cut run left, so that the next start builds it anew: the caller says that it
/// may pay again.
pub fn forget_session(store: &Store, id: &str, run: &str) -> Result<()> {
    check_id(id)?;
    // Says what is wrong with an experiment that is not there or damaged.
    store.experiment(id)?;
    let _held = lock(&store.experiment_dir(id).join(worker::LOCK))
        .map_err(|e| format!("\"{id}\" cannot be changed while it runs, stop it first: {e}"))?;
    let experiment = store.experiment(id)?;
    let run = experiment
        .runs
        .iter()
        .find(|r| r.id == run)
        .ok_or_else(|| format!("\"{id}\" has no run \"{run}\""))?;
    let mut run = run.clone();
    // A killed worker left it `Building`: recovered first, as a start would, so that a finished session is kept.
    if run.outcome.state == State::Building {
        recover::recover(&experiment.versions, &mut run)?;
    }
    // A cut one too: going on with it can fail for ever. A missing `outcome.json` is damage, not a cut session.
    // With a damaged note too: building it again is the way out of one.
    let cut = run.dir.join("outcome.json").is_file()
        && session::note(&run.dir).map_or(true, |note| note.is_some_and(|n| !n.spent_nothing()));
    if run.outcome.state != State::Waiting || !(run.outcome.lost || cut) {
        return Err(format!(
            "run \"{}\" holds no session: only a lost one or one that was cut is built again",
            run.id
        ));
    }
    if let Some(version) = experiment.versions.iter().find(|v| v.id == run.version) {
        session::forget(&version.model, &run.dir);
    }
    build::clear_work(&run.dir);
    build::clear(&run.dir)?;
    write_json(&run.dir.join("outcome.json"), &Outcome::default())
}

/// The lock of an experiment. A moment of patience: a look at it by `is_running` holds it for a moment.
fn lock(path: &Path) -> Result<File> {
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(at(path))?;
    for _ in 0..50 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(10)),
            Err(TryLockError::Error(e)) => return Err(at(path)(e)),
        }
    }
    Err("this experiment is already running".into())
}

fn run(work: &Work) {
    let builders = (work.experiment.parallel as usize).min(work.queue().len());
    thread::scope(|scope| {
        for _ in 0..builders {
            let spawned = thread::Builder::new()
                .name(THREAD.into())
                .spawn_scoped(scope, || builder(work));
            if let Err(e) = spawned {
                eprintln!("no thread: {e}");
            }
        }
    });
    let now = match work.store.experiment(&work.experiment.id) {
        Ok(now) => now,
        Err(e) => return eprintln!("{e}"),
    };
    for run in now.runs.iter().filter(|r| r.outcome.state == State::Built) {
        if work.stopped() {
            break;
        }
        photograph::photograph(work, run);
    }
}

fn builder(work: &Work) {
    while !work.stopped() {
        let Some(run) = work.next_run() else {
            break;
        };
        build::build(work, &run);
    }
}
