//! What changed on disk since the last look, whoever changed it. It works on the thread of the looks.

use std::collections::HashMap;
use std::path::PathBuf;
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
    /// Those whose files do not read, by their ids.
    pub damaged: Vec<Damaged>,
    /// The ids of those at work, damaged ones too.
    pub running: Vec<String>,
}

/// A benchmark whose files do not read.
#[derive(Clone, Debug, PartialEq)]
pub struct Damaged {
    pub id: String,
    pub folder: PathBuf,
    /// As the engine says it.
    pub error: String,
}

struct Known {
    found: std::result::Result<Arc<Experiment>, Damaged>,
    /// It did not read just now, and did before: another program may only hold a file for a moment.
    in_doubt: bool,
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
        let mut old = self.known.get_mut(id);
        let rests = |old: &Known| !old.running && !running && !old.in_doubt;
        if !thorough && old.as_deref().is_some_and(rests) {
            return false;
        }
        // Before the reading, for the same reason.
        let mark = source.mark(id);
        // The mark does not cover every file that can be damaged, so a damaged one is always read again.
        let is_as_read = |old: &Known| old.mark == mark && old.found.is_ok() && !old.in_doubt;
        let read = match &old {
            Some(old) if is_as_read(old) => None,
            _ => Some(source.experiment(id)),
        };
        let was_running = old.as_deref().is_some_and(|old| old.running);
        let found = match (read, &mut old) {
            (Some(Ok(experiment)), _) => Ok(Arc::new(experiment)),
            (Some(Err(_)), Some(old)) if old.found.is_ok() && !old.in_doubt => {
                old.in_doubt = true;
                old.running = running;
                return was_running != running;
            }
            (Some(Err(error)), _) => Err(Damaged {
                id: id.to_owned(),
                folder: source.folder(id),
                error,
            }),
            (None, old) => {
                if let Some(old) = old {
                    old.running = running;
                }
                return was_running != running;
            }
        };
        let is_same = found.is_err() && old.is_some_and(|old| old.found == found);
        let known = Known {
            found,
            in_doubt: false,
            mark,
            running,
        };
        self.known.insert(id.to_owned(), known);
        !is_same || was_running != running
    }

    fn news(&self) -> News {
        let found = || self.known.values().map(|k| &k.found);
        let mut experiments: Vec<_> = found().flatten().cloned().collect();
        experiments.sort_by(|a, b| (b.created, &b.id).cmp(&(a.created, &a.id)));
        let damaged = found().filter_map(|f| f.as_ref().err());
        let mut damaged: Vec<_> = damaged.cloned().collect();
        damaged.sort_by(|a, b| a.id.cmp(&b.id));
        let is_running = |id: &&String| self.known.get(*id).is_some_and(|k| k.running);
        let ids = experiments.iter().map(|e| &e.id);
        let ids = ids.chain(damaged.iter().map(|d| &d.id));
        News {
            running: ids.filter(is_running).cloned().collect(),
            experiments,
            damaged,
        }
    }
}
