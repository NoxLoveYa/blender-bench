//! An experiment at work: `parallel` builds at once, then the pictures one at a time.

mod build;
mod photograph;

use std::collections::VecDeque;
use std::fs::{self, File, TryLockError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use crate::files::{at, write_json};
use crate::{Experiment, Outcome, Result, Run, Runner, State, Store};

/// The name of every thread of a runner.
pub const THREAD: &str = "bench-runner";

type Changed = Box<dyn Fn() + Send + Sync>;

/// What the threads of one runner share.
struct Work {
    store: Store,
    experiment: Experiment,
    changed: Changed,
    stop: Arc<AtomicBool>,
    /// No more builds start: something that is not the model's fault went wrong.
    halted: AtomicBool,
    queue: Mutex<VecDeque<Run>>,
}

impl Work {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn queue(&self) -> MutexGuard<'_, VecDeque<Run>> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, run: &Run, outcome: &Outcome) {
        // The next start does the run again, so a full disk must not stop the others.
        if let Err(e) = write_json(&run.dir.join("outcome.json"), outcome) {
            eprintln!("{e}");
        }
        (self.changed)();
    }
}

pub fn start(store: Store, id: &str, changed: Changed) -> Result<Runner> {
    let experiment = store.experiment(id)?;
    // Held while this runner lives: so a `Building` on disk is from a crash when we get it.
    let lock_file = store.experiment_dir(id).join("lock");
    let lock = File::create(&lock_file).map_err(at(&lock_file))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err("this experiment is already running".into()),
        Err(TryLockError::Error(e)) => return Err(at(&lock_file)(e)),
    }
    // Read again: another runner may have ended between the first read and the lock.
    let mut experiment_now = store.experiment(&experiment.id)?;
    for run in &mut experiment_now.runs {
        recover(run)?;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicBool::new(true));
    let queue = experiment_now
        .runs
        .iter()
        .filter(|r| r.outcome.state == State::Waiting)
        .cloned()
        .collect();
    let work = Work {
        store,
        experiment: experiment_now,
        changed,
        stop: stop.clone(),
        halted: AtomicBool::new(false),
        queue: Mutex::new(queue),
    };
    let done = running.clone();
    let thread = thread::Builder::new()
        .name(THREAD.into())
        .spawn(move || {
            run(&work);
            drop(lock);
            done.store(false, Ordering::SeqCst);
            (work.changed)();
        })
        .map_err(|e| format!("no thread: {e}"))?;
    Ok(Runner {
        stop,
        running,
        thread: Mutex::new(Some(thread)),
    })
}

/// Puts a run that a crash left half done back to the step before.
fn recover(run: &mut Run) -> Result<()> {
    let state = match run.outcome.state {
        State::Building => State::Waiting,
        State::Photographing => State::Built,
        _ => return Ok(()),
    };
    if state == State::Waiting {
        // Its work folder stayed behind, where a later build could read it.
        if let Ok(folder) = fs::read_to_string(run.dir.join(build::WORK_NOTE)) {
            build::remove_work(folder.trim().as_ref());
        }
        run.outcome = Outcome::default();
    }
    run.outcome.state = state;
    write_json(&run.dir.join("outcome.json"), &run.outcome)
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
    let built = work
        .experiment
        .runs
        .iter()
        .filter_map(|run| match work.store.experiment(&work.experiment.id) {
            Ok(now) => now.runs.into_iter().find(|r| r.id == run.id),
            Err(e) => {
                eprintln!("{e}");
                None
            }
        })
        .filter(|run| run.outcome.state == State::Built)
        .collect::<Vec<_>>();
    for run in &built {
        if work.stopped() {
            break;
        }
        photograph::photograph(work, run);
    }
}

fn builder(work: &Work) {
    while !work.stopped() && !work.halted.load(Ordering::SeqCst) {
        let Some(run) = work.queue().pop_front() else {
            break;
        };
        build::build(work, &run);
    }
}
