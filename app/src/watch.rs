//! What changed on disk since the last look, whoever changed it. It works on the thread of the looks.

use std::collections::HashMap;
use std::sync::Arc;

use bench::{Experiment, Result};

use crate::source::Source;

/// One that rests has its files looked at once in so many looks: a build of it could begin and end between two.
const REST: usize = 10;

/// All there is now.
#[derive(Clone, Debug, PartialEq)]
pub struct News {
    /// Newest first. One that did not change is the same `Arc` as before.
    pub experiments: Vec<Arc<Experiment>>,
    /// The ids of those at work.
    pub running: Vec<String>,
}

struct Known {
    experiment: Arc<Experiment>,
    mark: u64,
    running: bool,
}

#[derive(Default)]
pub struct Watch {
    known: HashMap<String, Known>,
    looks: usize,
    /// Why the last look saw nothing.
    trouble: Option<String>,
}

impl Watch {
    /// `None` when nothing is new. Reads only the experiments that changed; `all` looks at the files of each.
    pub fn look(&mut self, source: &dyn Source, all: bool) -> Option<Result<News>> {
        let ids = match source.ids() {
            Ok(ids) => ids,
            Err(trouble) => {
                self.looks += 1;
                let is_new = self.trouble.as_ref() != Some(&trouble);
                self.trouble = Some(trouble.clone());
                return is_new.then_some(Err(trouble));
            }
        };
        let mut is_new = self.looks == 0 || self.trouble.take().is_some();
        let before = self.known.len();
        self.known.retain(|id, _| ids.contains(id));
        is_new |= self.known.len() != before;
        for (i, id) in ids.iter().enumerate() {
            is_new |= self.look_at(source, id, all || (self.looks + i).is_multiple_of(REST));
        }
        self.looks += 1;
        is_new.then(|| Ok(self.news()))
    }

    /// Whether something about this one is new.
    fn look_at(&mut self, source: &dyn Source, id: &str, thorough: bool) -> bool {
        // Before the files: what a process wrote until it ended is seen now or in the next look.
        let running = source.is_running(id);
        let old = self.known.get_mut(id);
        if !thorough && old.as_ref().is_some_and(|old| !old.running && !running) {
            return false;
        }
        // Before the reading, for the same reason.
        let mark = source.mark(id);
        let read = if old.as_ref().is_some_and(|old| old.mark == mark) {
            None
        } else {
            // One that can't be read is left out, or stays as it was, and is tried again.
            source.experiment(id).ok()
        };
        match (old, read) {
            (Some(old), None) => std::mem::replace(&mut old.running, running) != running,
            (_, Some(experiment)) => {
                let known = Known {
                    experiment: Arc::new(experiment),
                    mark,
                    running,
                };
                self.known.insert(id.to_owned(), known);
                true
            }
            (None, None) => false,
        }
    }

    fn news(&self) -> News {
        let mut all: Vec<_> = self.known.values().collect();
        all.sort_by(|a, b| {
            let key = |k: &Known| (k.experiment.created, k.experiment.id.clone());
            key(b).cmp(&key(a))
        });
        let at_work = all.iter().filter(|k| k.running);
        News {
            running: at_work.map(|k| k.experiment.id.clone()).collect(),
            experiments: all.iter().map(|k| k.experiment.clone()).collect(),
        }
    }
}
