//! The model that a build at work has written so far, and the copies of it that are shown: the build's own file is
//! read once and let go. Neither the name of a copy nor its place tells whose it is.

use std::fs::{self, File};
use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher, RandomState};
use std::io::{self, Read as _};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use crate::Run;
use crate::files::{is_link, is_reparse};
use crate::written::{Stamp, files, is_still, open_within, work_folder};

const LARGEST: u64 = 256 << 20;

/// Follows the model that a build at work writes: its `out/model.glb`, else its newest `.glb`.
pub struct Models {
    run: PathBuf,
    /// The file that was read last, so that it is read once per change.
    read: Option<(PathBuf, Stamp)>,
    /// A hash of the bytes given last, and when their file was written.
    given: Option<(u64, SystemTime)>,
}

impl Models {
    pub fn new(run: &Run) -> Self {
        Self {
            run: run.dir.clone(),
            read: None,
            given: None,
        }
    }

    /// The bytes of a whole GLB, only when they are others than at the last look.
    pub fn look(&mut self) -> Option<Vec<u8>> {
        let folder = work_folder(&self.run)?;
        self.latest(&folder)
    }

    fn latest(&mut self, folder: &Path) -> Option<Vec<u8>> {
        let named = named(folder);
        let is_named = named.is_some();
        let newest = || {
            let found = files(folder, "glb", LARGEST).into_iter();
            found.max_by_key(|(_, stamp)| *stamp)
        };
        let (path, stamp) = named.or_else(newest)?;
        if self.read.as_ref() == Some(&(path.clone(), stamp)) {
            return None;
        }
        // An older one is no news: the latest is being written anew, or is gone.
        if !is_named && self.given.is_some_and(|(_, at)| stamp.0 < at) {
            return None;
        }
        if !is_still(stamp) {
            return None;
        }
        let bytes = whole(folder, &path)?;
        self.read = Some((path, stamp));
        let hash = BuildHasherDefault::<DefaultHasher>::default().hash_one(&bytes);
        let before = self.given.replace((hash, stamp.0));
        before.is_none_or(|(old, _)| old != hash).then_some(bytes)
    }
}

/// `out/model.glb`, when there is one. It goes before every other.
fn named(folder: &Path) -> Option<(PathBuf, Stamp)> {
    let out = folder.join("out");
    if is_link(folder) || is_link(&out) {
        return None;
    }
    let path = out.join("model.glb");
    let data = fs::symlink_metadata(&path).ok()?;
    if !data.is_file() || is_reparse(&data) {
        return None;
    }
    Some((path, (data.modified().ok()?, data.len())))
}

/// All of the GLB in the work folder `folder`, or none while it is not all there: its head says how long it is. The
/// file is open only meanwhile, and shared for all.
fn whole(folder: &Path, path: &Path) -> Option<Vec<u8>> {
    let mut file = open_within(folder, path)?;
    let length = file.metadata().ok()?.len();
    if length > LARGEST {
        return None;
    }
    // The magic, the version and the length.
    let mut bytes = vec![0; 12];
    file.read_exact(&mut bytes).ok()?;
    let said = u32::from_le_bytes(*bytes[8..].first_chunk()?);
    if bytes[..8] != *b"glTF\x02\0\0\0" || u64::from(said) != length {
        return None;
    }
    file.take(length).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == length).then_some(bytes)
}

/// A copy of a model, removed when it is dropped.
#[derive(Debug)]
pub struct Snapshot {
    path: PathBuf,
}

impl Snapshot {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // One that stays goes with its folder, at a later start.
        let _ = fs::remove_file(&self.path);
    }
}

/// Where one app keeps its copies: a folder of its own in `base`, with a lock beside it that Windows frees when the
/// app is gone.
pub struct Snapshots {
    folder: PathBuf,
    /// Held while a copy is made. True: no further one is.
    closed: Mutex<bool>,
    _lock: File,
}

impl Snapshots {
    pub fn new(base: &Path) -> io::Result<Self> {
        fs::create_dir_all(base)?;
        let folder = base.join(any_name());
        // Shared with nobody: while it is held, no other app removes it.
        let lock = File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(folder.with_extension("lock"))?;
        Ok(Self {
            folder,
            closed: Mutex::new(false),
            _lock: lock,
        })
    }

    pub fn copy(&self, bytes: &[u8]) -> Option<Snapshot> {
        let closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        if *closed {
            return None;
        }
        fs::create_dir_all(&self.folder).ok()?;
        let path = self.folder.join(any_name()).with_extension("glb");
        // Also a half-written one is removed.
        let copy = Snapshot { path };
        fs::write(&copy.path, bytes).ok()?;
        Some(copy)
    }

    /// Removes every copy, also those still in use, and none is made from now on: for the end of the app.
    pub fn close(&self) {
        let mut closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        *closed = true;
        let _ = fs::remove_dir_all(&self.folder);
    }

    /// Removes what apps in `base` left that are gone, such as after a crash.
    pub fn sweep(base: &Path) {
        for entry in fs::read_dir(base).into_iter().flatten().flatten() {
            let lock = entry.path().with_extension("lock");
            match fs::remove_file(&lock) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {}
                _ => drop(fs::remove_dir_all(lock.with_extension(""))),
            }
        }
    }
}

/// Random: it tells nothing of the model, its run or how many came before.
fn any_name() -> String {
    format!("{:016x}", RandomState::new().hash_one(0))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A whole GLB that holds `content`, which is all that the follower reads of it.
    fn glb(content: &str) -> Vec<u8> {
        let length = (12 + content.len() as u32).to_le_bytes();
        [b"glTF\x02\0\0\0", &length[..], content.as_bytes()].concat()
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("bench-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("out")).unwrap();
        folder
    }

    /// A file that was written `age` seconds ago.
    fn write(file: &Path, bytes: &[u8], age: u64) {
        fs::write(file, bytes).unwrap();
        let at = SystemTime::now() - Duration::from_secs(age);
        let written = File::options().write(true).open(file).unwrap();
        written.set_modified(at).unwrap();
    }

    fn follower() -> Models {
        Models {
            run: PathBuf::new(),
            read: None,
            given: None,
        }
    }

    #[test]
    fn only_a_whole_model_that_is_no_longer_written_is_taken() {
        let folder = scratch("models-whole");
        let file = folder.join("out/model.glb");
        let (first, next) = (glb("first"), glb("the next one"));
        let mut models = follower();
        write(&file, &first, 60);
        assert_eq!(models.latest(&folder), Some(first.clone()));
        // Half of it, more than all of it, another format and another version of the format.
        let longer = [&next[..], b"x"].concat();
        let mut other = next.clone();
        other[4] = 1;
        for (age, bytes) in [
            (50, &next[..next.len() / 2]),
            (40, &longer),
            (30, b"not a model"),
            (20, &other),
        ] {
            write(&file, bytes, age);
            assert_eq!(models.latest(&folder), None, "{age}");
        }
        write(&file, &next, 0);
        assert_eq!(models.latest(&folder), None);
        write(&file, &next, 2);
        assert_eq!(models.latest(&folder), Some(next));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_same_bytes_again_are_no_new_model() {
        let folder = scratch("models-same");
        let file = folder.join("out/model.glb");
        let mut models = follower();
        write(&file, &glb("one"), 60);
        assert!(models.latest(&folder).is_some());
        write(&file, &glb("one"), 30);
        assert_eq!(models.latest(&folder), None);
        write(&file, &glb("two"), 20);
        assert_eq!(models.latest(&folder), Some(glb("two")));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_named_model_goes_before_a_newer_other_one() {
        let folder = scratch("models-named");
        let mut models = follower();
        write(&folder.join("old.glb"), &glb("old"), 60);
        write(&folder.join("part.GLB"), &glb("part"), 30);
        assert_eq!(models.latest(&folder), Some(glb("part")));
        // Written anew: the one before it is not shown in its place.
        write(&folder.join("part.GLB"), b"glTF", 20);
        assert_eq!(models.latest(&folder), None);
        // Also one that is older than what was shown.
        write(&folder.join("out/model.glb"), &glb("model"), 40);
        write(&folder.join("part.GLB"), &glb("part anew"), 10);
        assert_eq!(models.latest(&folder), Some(glb("model")));
        // And one that is being written anew keeps its place.
        write(&folder.join("out/model.glb"), b"glTF", 5);
        assert_eq!(models.latest(&folder), None);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_copy_tells_nothing_and_goes_with_its_last_user() {
        let folder = scratch("models-copies");
        let base = folder.join("copies");
        let copies = Snapshots::new(&base).unwrap();
        let (one, two) = (
            copies.copy(&glb("opus")).unwrap(),
            copies.copy(&glb("opus")).unwrap(),
        );
        assert_ne!(one.path(), two.path());
        for copy in [&one, &two] {
            assert_eq!(fs::read(copy.path()).unwrap(), glb("opus"));
            let below = copy.path().strip_prefix(&base).unwrap();
            let name = below.with_extension("");
            let is_random = |part: &std::ffi::OsStr| {
                let part = part.to_str().unwrap();
                part.len() == 16 && part.bytes().all(|b| b.is_ascii_hexdigit())
            };
            assert_eq!(name.iter().count(), 2);
            assert!(name.iter().all(is_random), "{name:?}");
        }
        let path = one.path().to_path_buf();
        drop(one);
        assert!(!path.exists() && two.path().exists());
        drop((two, copies));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn what_a_gone_app_left_is_removed_and_no_other() {
        let folder = scratch("models-sweep");
        let base = folder.join("copies");
        let running = Snapshots::new(&base).unwrap();
        let kept = running.copy(&glb("kept")).unwrap();
        let gone = Snapshots::new(&base).unwrap();
        let left = gone.copy(&glb("left")).unwrap();
        let path = left.path().to_path_buf();
        // As after a crash: nothing was dropped but what Windows frees itself.
        std::mem::forget(left);
        drop(gone);
        // One whose lock is gone already.
        fs::create_dir_all(base.join("0000000000000000")).unwrap();
        Snapshots::sweep(&base);
        assert!(kept.path().exists() && !path.exists());
        let entries = fs::read_dir(&base).unwrap().count();
        // The folder of the running one and its lock.
        assert_eq!(entries, 2);
        drop((kept, running));
        fs::remove_dir_all(&folder).unwrap();
    }
}
