//! Makes a `.glb` of a `.blend` that a build at work saved, with `blender/convert.py` in a headless Blender that the
//! build must not notice: one at a time, at idle priority, on a copy in a folder of the app. It says nothing: what it
//! reads could tell whose it is.

use std::collections::HashMap;
use std::fs::{self, File};
use std::hash::{BuildHasher as _, RandomState};
use std::io::{Read as _, Write};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use crate::Snapshots;
use crate::files::remove_whole;
use crate::lent::{Lent, copy_until};
use crate::models::{any_name, whole};
use crate::process::{Ended, Tree};
use crate::textures;
use crate::written::{Stamp, open_within};

/// Of this program, so that it always fits it, whatever store the app works with.
const SCRIPT: &str = include_str!("../../../blender/convert.py");
/// Of all of Blender: one that needs more fails, and the build keeps the memory.
const MEMORY: usize = 4 << 30;

/// A build, by its run and its start: one that is built again is another one.
pub(crate) type Key = (PathBuf, Option<u64>);

#[derive(Clone, Copy)]
pub struct Pace {
    /// How long a conversion may take.
    pub limit: Duration,
    /// Between the starts of two of one build.
    pub interval: Duration,
    /// How long the first that waits does so, so that the others are there to choose from.
    pub gather: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            limit: Duration::from_secs(3 * 60),
            interval: Duration::from_secs(60),
            gather: Duration::from_millis(1500),
        }
    }
}

/// A `.blend` that is newer than the model that shows of its build.
#[derive(Clone)]
pub struct Want {
    /// The work folder that holds it.
    pub folder: PathBuf,
    pub blend: PathBuf,
    pub stamp: (SystemTime, u64),
    /// When the model that shows now was written. The oldest comes first, and before it one that has none.
    pub shown: Option<SystemTime>,
}

#[derive(Default)]
struct Past {
    started: Option<Instant>,
    /// Not tried again.
    failed: Option<Stamp>,
}

#[derive(Default)]
struct State {
    allowed: bool,
    closed: bool,
    /// And since when.
    wants: HashMap<Key, (Want, Instant)>,
    /// What was made and not taken, with the time of its `.blend`.
    done: HashMap<Key, (SystemTime, Vec<u8>)>,
    past: HashMap<Key, Past>,
    /// The build at work on, the time of its `.blend`, and what ends it.
    running: Option<(Key, SystemTime, Arc<AtomicBool>)>,
    /// Orders builds that are alike, so that their order says nothing of the runs.
    lot: RandomState,
}

impl State {
    fn cancel(&self) {
        if let Some((.., cancel)) = &self.running {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    fn next(&self, pace: &Pace) -> Option<(Key, Want)> {
        let ready = self.wants.iter().filter(|(key, (want, _))| {
            let past = self.past.get(*key);
            !self.done.contains_key(*key)
                && past.is_none_or(|p| {
                    p.failed != Some(want.stamp)
                        && p.started.is_none_or(|at| at.elapsed() >= pace.interval)
                })
        });
        let ready: Vec<_> = ready.collect();
        if !ready
            .iter()
            .any(|(_, (_, since))| since.elapsed() >= pace.gather)
        {
            return None;
        }
        let turn =
            |(key, (want, _)): &(&Key, &(Want, Instant))| (want.shown, self.lot.hash_one(key));
        let first = ready.into_iter().min_by_key(turn)?;
        Some((first.0.clone(), first.1.0.clone()))
    }
}

struct Tools {
    blender: PathBuf,
    snapshots: Arc<Snapshots>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let waited = self.changed.wait_timeout(state, Duration::from_millis(200));
        waited.unwrap_or_else(PoisonError::into_inner).0
    }
}

/// The converter of one app, with a thread of its own, so that nothing else waits for it. It does nothing until it is
/// allowed to.
pub struct Converter {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Converter {
    /// It works in folders of `snapshots`, which must be closed after it.
    pub fn new(blender: PathBuf, snapshots: Arc<Snapshots>, pace: Pace) -> Self {
        let shared = Arc::new(Shared::default());
        let tools = Tools { blender, snapshots };
        let theirs = shared.clone();
        let thread = thread::spawn(move || work(&theirs, &tools, &pace));
        Self {
            shared,
            thread: Mutex::new(Some(thread)),
        }
    }

    /// Not allowed: what is at work ends at once, and nothing waits or is kept.
    pub fn allow(&self, allowed: bool) {
        let mut state = self.shared.state();
        state.allowed = allowed;
        if !allowed {
            state.cancel();
            state.wants.clear();
            state.done.clear();
        }
        self.shared.changed.notify_all();
    }

    /// What this build wants converted now. `exported`: when its own model was written; one at work that is not newer is
    /// ended.
    pub fn want(
        &self,
        key: &(PathBuf, Option<u64>),
        want: Option<Want>,
        exported: Option<SystemTime>,
    ) {
        let mut state = self.shared.state();
        if !state.allowed {
            return;
        }
        if let Some((of, saved, _)) = &state.running
            && of == key
            && exported.is_some_and(|at| at >= *saved)
        {
            state.cancel();
        }
        match want {
            Some(want) => {
                // It has waited since the first one, also when the build has saved again since.
                let since = state
                    .wants
                    .get(key)
                    .map_or_else(Instant::now, |(_, since)| *since);
                state.wants.insert(key.clone(), (want, since));
            }
            None => drop(state.wants.remove(key)),
        }
    }

    /// The `.glb` that was made for this build, with the time of its `.blend`.
    pub fn take(&self, key: &(PathBuf, Option<u64>)) -> Option<(SystemTime, Vec<u8>)> {
        self.shared.state().done.remove(key)
    }

    /// Only of these builds: the others are over.
    pub fn keep(&self, is_there: impl Fn(&(PathBuf, Option<u64>)) -> bool) {
        let mut state = self.shared.state();
        if state.running.as_ref().is_some_and(|(of, ..)| !is_there(of)) {
            state.cancel();
        }
        state.wants.retain(|key, _| is_there(key));
        state.done.retain(|key, _| is_there(key));
        state.past.retain(|key, _| is_there(key));
    }

    /// For good: waits until no Blender runs and its files are gone.
    pub fn close(&self) {
        let mut state = self.shared.state();
        state.closed = true;
        state.cancel();
        drop(state);
        self.shared.changed.notify_all();
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        self.close();
    }
}

enum Made {
    Glb(Vec<u8>),
    Failed,
    /// Ended, or the file changed as it was copied.
    Nothing,
}

fn work(shared: &Shared, tools: &Tools, pace: &Pace) {
    let mut state = shared.state();
    while !state.closed {
        let Some((key, want)) = state.next(pace) else {
            state = shared.wait(state);
            continue;
        };
        // One Blender for all windows of the app, of which each is a process.
        let Ok(turn) = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(tools.snapshots.turn())
        else {
            state = shared.wait(state);
            continue;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let before = state.past.entry(key.clone()).or_default().started;
        state.past.entry(key.clone()).or_default().started = Some(Instant::now());
        state.running = Some((key.clone(), want.stamp.0, cancel.clone()));
        drop(state);
        let made = convert(tools, &want, pace.limit, &cancel);
        drop(turn);
        state = shared.state();
        state.running = None;
        // The next look says whether it is still wanted.
        state.wants.remove(&key);
        match made {
            Made::Glb(bytes) if !cancel.load(Ordering::SeqCst) => {
                state.done.insert(key, (want.stamp.0, bytes));
            }
            Made::Failed if !cancel.load(Ordering::SeqCst) => {
                state.past.entry(key).or_default().failed = Some(want.stamp);
            }
            // Not for a build that is over, which `keep` has forgotten.
            _ => {
                if let Some(past) = state.past.get_mut(&key) {
                    past.started = before;
                }
            }
        }
    }
}

fn convert(tools: &Tools, want: &Want, limit: Duration, cancel: &AtomicBool) -> Made {
    let Some(room) = tools.snapshots.room() else {
        return Made::Nothing;
    };
    let made = convert_in(&room, tools, want, limit, cancel);
    // One that stays goes with its folder, at a later start.
    let _ = remove_whole(&room);
    made
}

fn convert_in(
    room: &Path,
    tools: &Tools,
    want: &Want,
    limit: Duration,
    cancel: &AtomicBool,
) -> Made {
    let copy = room.join(any_name()).with_extension("blend");
    let Some(beside) = want.blend.parent() else {
        return Made::Nothing;
    };
    let script = room.join("convert.py");
    let copied = || File::create(&copy).is_ok_and(|mut to| copy_still(want, &mut to, cancel));
    if fs::write(&script, SCRIPT).is_err() || !copied() {
        return Made::Nothing;
    }
    let glb = room.join(any_name()).with_extension("glb");
    let mut command = Command::new(&tools.blender);
    command
        // A `.blend` is not trusted: none of its scripts runs.
        .args([
            "-b",
            "--factory-startup",
            "--disable-autoexec",
            "--offline-mode",
            "--threads",
            "2",
            "--python-exit-code",
            "1",
            "--python",
        ])
        .arg(&script)
        .arg("--")
        .args([&copy, &glb])
        .args([beside, &want.folder])
        // Whatever Blender writes on the way stays in the room.
        .current_dir(room)
        .envs([("TEMP", room), ("TMP", room)])
        .envs([("OMP_NUM_THREADS", "2"), ("OPENBLAS_NUM_THREADS", "2")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut answered = false;
    let ended = Tree::spawn_idle(&mut command, MEMORY).and_then(|tree| {
        tree.watch(limit, cancel, |at_work| {
            // Nothing is copied for a Blender that is over.
            answered =
                answered || at_work && textures::answer(&want.folder, room, cancel, &mut |_, _| {});
        })
    });
    match ended {
        Ok((Ended::Stopped, _)) => Made::Nothing,
        Ok((Ended::Exit(status), _)) if status.success() => {
            whole(room, &glb, cancel).map_or(Made::Failed, Made::Glb)
        }
        _ => Made::Failed,
    }
}

/// Copies the `.blend` as it was found, and lets it go: at once when the build needs it or `cancel` says so.
fn copy_still(want: &Want, to: &mut impl Write, cancel: &AtomicBool) -> bool {
    let Some(mut file) = open_within(&want.folder, &want.blend) else {
        return false;
    };
    let is_same = |file: &Lent| {
        let data = file.handle().metadata();
        data.is_ok_and(|d| d.modified().is_ok_and(|at| (at, d.len()) == want.stamp))
    };
    if !is_same(&file) {
        return false;
    }
    let copied = copy_until(cancel, &mut (&mut file).take(want.stamp.1), to);
    copied == Some(want.stamp.1) && is_same(&file)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Takes the pieces, and asks for the cancel while the copy waits for it to take the first.
    struct Holds<'a> {
        cancel: &'a AtomicBool,
        taken: u64,
    }

    impl Write for Holds<'_> {
        fn write(&mut self, piece: &[u8]) -> std::io::Result<usize> {
            self.cancel.store(true, Ordering::SeqCst);
            self.taken += piece.len() as u64;
            Ok(piece.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_copy_that_is_cancelled_takes_no_further_piece() {
        const PIECE: u64 = 1 << 20;
        let folder = std::env::temp_dir().join(format!("bench-cancel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let blend = folder.join("model.blend");
        fs::write(&blend, vec![0; 3 * PIECE as usize]).unwrap();
        let data = fs::metadata(&blend).unwrap();
        let want = Want {
            folder: folder.clone(),
            blend,
            stamp: (data.modified().unwrap(), data.len()),
            shown: None,
        };
        let cancel = AtomicBool::new(false);
        let mut to = Holds {
            cancel: &cancel,
            taken: 0,
        };
        assert!(!copy_still(&want, &mut to, &cancel));
        assert_eq!(to.taken, PIECE);
        fs::remove_dir_all(&folder).unwrap();
    }
}
