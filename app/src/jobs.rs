//! Work off the UI thread. What it brings back runs on the UI thread, in `App::pump`.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;

use crate::App;
use crate::pictures::{self, Want};
use crate::source::Source;

/// Runs on the UI thread.
pub type Done = Box<dyn FnOnce(&App) + Send>;
/// Runs on the thread of its queue, in its order.
pub type Task = Box<dyn FnOnce() -> Done + Send>;

/// Hands `Done` over and wakes the UI thread.
#[derive(Clone)]
struct Back {
    done: Sender<Done>,
}

impl Back {
    fn send(&self, done: Done) {
        if self.done.send(done).is_ok() {
            // Without an event loop, in a test, nobody is woken: that one calls `App::wait`.
            let _ = slint::invoke_from_event_loop(App::pump_current);
        }
    }
}

/// Gives a thread work, from any thread.
#[derive(Clone)]
pub struct Tasks {
    queue: Sender<Task>,
    open: Arc<AtomicUsize>,
}

impl Tasks {
    pub fn add(&self, task: impl FnOnce() -> Done + Send + 'static) {
        self.open.fetch_add(1, Ordering::SeqCst);
        if self.queue.send(Box::new(task)).is_err() {
            self.open.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[derive(Default)]
struct Wanted {
    next: VecDeque<Want>,
    /// A thread has it now.
    loading: HashSet<Want>,
    ended: bool,
}

#[derive(Default)]
struct Board {
    wanted: Mutex<Wanted>,
    more: Condvar,
}

impl Board {
    fn wanted(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Jobs {
    pub tasks: Tasks,
    /// The looks at what changed: a stop that takes its time does not hold them up.
    pub looks: Tasks,
    /// The reads of what the builds at work do: a long log or a large render holds up nothing the user asks for.
    pub live: Tasks,
    /// The models of finished builds: reading one, or waiting until the viewer lets it go, holds up no stop or start.
    pub models: Tasks,
    pub post: Post,
    done: Receiver<Done>,
    /// Asked for and not back yet.
    open: Arc<AtomicUsize>,
    board: Arc<Board>,
}

/// Hands work over to the UI thread, for threads that are not of the queues.
#[derive(Clone)]
pub struct Post {
    back: Back,
    open: Arc<AtomicUsize>,
}

impl Post {
    pub fn send(&self, done: Done) {
        self.open.fetch_add(1, Ordering::SeqCst);
        self.back.send(done);
    }
}

impl Jobs {
    pub fn new(source: Arc<dyn Source>) -> Self {
        let (sender, done) = mpsc::channel();
        let open = Arc::new(AtomicUsize::new(0));
        let back = Back { done: sender };
        let worker = || {
            let (queue, tasks) = mpsc::channel::<Task>();
            let back = back.clone();
            thread::spawn(move || {
                for task in tasks {
                    back.send(task());
                }
            });
            Tasks {
                queue,
                open: open.clone(),
            }
        };
        let (tasks, looks, live, models) = (worker(), worker(), worker(), worker());
        let board = Arc::new(Board::default());
        let cores = thread::available_parallelism().map_or(4, |n| n.get());
        for _ in 0..cores.saturating_sub(2).clamp(1, 4) {
            let (board, source, back) = (board.clone(), source.clone(), back.clone());
            thread::spawn(move || load(&board, &*source, &back));
        }
        Self {
            tasks,
            looks,
            live,
            models,
            post: Post {
                back,
                open: open.clone(),
            },
            done,
            open,
            board,
        }
    }

    /// Loads these pictures, the first ones first. What was asked before and is not at work is forgotten.
    pub fn want(&self, pictures: impl IntoIterator<Item = Want>) {
        let mut wanted = self.board.wanted();
        let before = wanted.next.len();
        let next = pictures
            .into_iter()
            .filter(|p| !wanted.loading.contains(p))
            .collect::<VecDeque<_>>();
        self.open.fetch_add(next.len(), Ordering::SeqCst);
        self.open.fetch_sub(before, Ordering::SeqCst);
        wanted.next = next;
        drop(wanted);
        self.board.more.notify_all();
    }

    pub fn next_done(&self) -> Option<Done> {
        let done = self.done.try_recv().ok()?;
        self.open.fetch_sub(1, Ordering::SeqCst);
        Some(done)
    }

    /// Waits for the next one; `None` when nothing is open.
    pub fn wait_done(&self) -> Option<Done> {
        if self.open.load(Ordering::SeqCst) == 0 {
            return None;
        }
        let done = self.done.recv().ok()?;
        self.open.fetch_sub(1, Ordering::SeqCst);
        Some(done)
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.board.wanted().ended = true;
        self.board.more.notify_all();
    }
}

/// One thread that loads pictures.
fn load(board: &Board, source: &dyn Source, back: &Back) {
    loop {
        let mut wanted = board.wanted();
        let want = loop {
            if wanted.ended {
                return;
            }
            match wanted.next.pop_front() {
                Some(want) => break want,
                None => wanted = board.more.wait(wanted).unwrap_or_else(|e| e.into_inner()),
            }
        };
        wanted.loading.insert(want.clone());
        drop(wanted);
        let loaded = pictures::load(source, &want);
        board.wanted().loading.remove(&want);
        back.send(Box::new(move |app| app.picture_loaded(want, loaded)));
    }
}
