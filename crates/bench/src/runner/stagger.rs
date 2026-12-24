//! Builds of one version begin with the same tokens, which the provider keeps in its cache once a request with them is
//! answered. Started at once, each would write them there anew: so one goes first and the others wait for its answer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::session;
use crate::{Version, agent};

/// The longest that a session is waited for, from when its build took its turn: preparing it can take long too.
const LIMIT: Duration = Duration::from_secs(60);

/// The fresh session of a version that others of it wait for.
pub struct First {
    model: String,
    log: PathBuf,
    since: Instant,
    spawned: AtomicBool,
    over: AtomicBool,
}

impl First {
    /// Whether none need wait any more: the model has worked, its build is over, or it had its time.
    pub fn answered(&self) -> bool {
        let worked = || {
            session::read(&self.log)
                .and_then(|log| agent::part(&self.model, &log, ""))
                .is_ok_and(|part| part.worked)
        };
        self.over.load(Ordering::SeqCst)
            || self.since.elapsed() >= LIMIT
            // Before the start, the log is not yet the one of this session.
            || self.spawned.load(Ordering::SeqCst) && worked()
    }
}

/// Held by the build that went first. When it is dropped, by whatever way, none waits any more.
pub struct Lead(Arc<First>);

impl Lead {
    pub fn spawned(&self) {
        self.0.spawned.store(true, Ordering::SeqCst);
    }
}

impl Drop for Lead {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::SeqCst);
    }
}

pub enum Turn {
    /// None of its version is on the way to an answer: this build goes now.
    First(Lead),
    /// It goes once that one has answered.
    After(Arc<First>),
}

/// The newest session of each version that others waited, or could have waited, for.
#[derive(Default)]
pub struct Stagger(Mutex<HashMap<String, Arc<First>>>);

impl Stagger {
    /// For the fresh build of `version` whose files are in `run`.
    pub fn turn(&self, version: &Version, run: &Path) -> Turn {
        let mut firsts = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(first) = firsts.get(&version.id).filter(|first| !first.answered()) {
            return Turn::After(first.clone());
        }
        let first = Arc::new(First {
            model: version.model.clone(),
            log: run.join(session::LOG),
            since: Instant::now(),
            spawned: AtomicBool::new(false),
            over: AtomicBool::new(false),
        });
        firsts.insert(version.id.clone(), first.clone());
        Turn::First(Lead(first))
    }
}
