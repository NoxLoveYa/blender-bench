//! The model that a build at work has written so far, and the copies of it that are shown: the build's own file is
//! read once and let go. Neither the name of a copy nor its place tells whose it is. It is the newer of the build's
//! `.glb` and of the one that was made of its `.blend` (`Converter`).

use std::fs::{self, File};
use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher, RandomState};
use std::io::{self, Read as _};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use crate::Run;
use crate::convert::{Converter, Key, Want};
use crate::files::{is_link, is_reparse};
use crate::glb::can_show;
use crate::lent::{Lent, copy_until};
use crate::written::{Stamp, files, is_still, is_still_for, open_within, work_folder};

const LARGEST: u64 = 256 << 20;
/// How long a `.blend` has not changed before it is converted.
const SAVED: Duration = Duration::from_secs(10);
/// How much newer than the `.glb` a `.blend` must be to be converted: an agent saves the one and exports the other just
/// after.
const CLEARLY: Duration = Duration::from_secs(20);

/// Follows the model that a build at work writes: its `out/model.glb`, else its newest `.glb`, or what was made of its
/// `out/model.blend`, else of its newest `.blend`, when that is newer.
pub struct Models {
    key: Key,
    /// The file that was read last, so that it is read once per change.
    read: Option<(PathBuf, Stamp)>,
    /// A hash of the bytes given last, and when their file was written; for a converted one that of its `.blend`.
    given: Option<(u64, SystemTime)>,
    /// The one made of a `.blend` while it is the newest, and when that was saved.
    converted: Option<(SystemTime, Vec<u8>)>,
    /// The `.glb` that was looked into last and whether it can be shown, so that a file is looked into once.
    checked: Option<(PathBuf, Stamp, bool)>,
}

impl Models {
    pub fn new(run: &Run) -> Self {
        Self {
            key: (run.dir.clone(), run.outcome.started),
            read: None,
            given: None,
            converted: None,
            checked: None,
        }
    }

    /// The next look gives the latest one in any case.
    pub fn again(&mut self) {
        (self.read, self.given) = (None, None);
    }

    /// The bytes of a whole GLB, only when they are others than at the last look. With a converter a newer `.blend` is
    /// asked for, and what it made comes with a later look.
    pub fn look(&mut self, converter: Option<&Converter>) -> Option<Vec<u8>> {
        let folder = work_folder(&self.key.0)?;
        if let Some((at, bytes)) = converter.and_then(|c| c.take(&self.key)) {
            self.take(at, bytes);
        }
        let glb = self.newest_glb(&folder);
        let exported = glb.as_ref().map(|(_, (at, _), _)| *at);
        let news = self.latest(&folder, glb);
        if let Some(converter) = converter {
            converter.want(&self.key, self.wanted(&folder, exported), exported);
        }
        news
    }

    /// The `.glb` that `newest` finds, only when it can be shown: one that is not all there, is none, has nothing to
    /// draw or is too large neither ends a conversion nor keeps a `.blend` from one.
    fn newest_glb(&mut self, folder: &Path) -> Option<Found> {
        let found = newest(folder, "glb")?;
        let (path, stamp, _) = &found;
        let can = match &self.checked {
            Some((of, at, can)) if of == path && at == stamp => *can,
            _ => {
                let can = shows(folder, path)?;
                // One that may still be written is looked into again.
                if is_still(*stamp) {
                    self.checked = Some((path.clone(), *stamp, can));
                }
                can
            }
        };
        can.then_some(found)
    }

    /// One that was made of a `.blend` that was saved at `at`. An older one than what was given never comes back.
    fn take(&mut self, at: SystemTime, bytes: Vec<u8>) {
        if self.given.is_none_or(|(_, given)| given < at) {
            self.converted = Some((at, bytes));
        }
    }

    /// `glb`: the one that `newest_glb` found.
    fn latest(&mut self, folder: &Path, glb: Option<Found>) -> Option<Vec<u8>> {
        let is_newer = |at| glb.as_ref().is_none_or(|(_, stamp, _)| stamp.0 <= at);
        if let Some((at, bytes)) = &self.converted
            && is_newer(*at)
        {
            let is_given = self.given.is_some_and(|(_, given)| given == *at);
            let (at, bytes) = (*at, (!is_given).then(|| bytes.clone())?);
            return self.give(bytes, at);
        }
        let (path, stamp, is_named) = glb?;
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
        let bytes = whole(folder, &path, &AtomicBool::new(false))?;
        self.read = Some((path, stamp));
        self.converted = None;
        self.give(bytes, stamp.0)
    }

    /// `bytes`, when they are others than those given last.
    fn give(&mut self, bytes: Vec<u8>, at: SystemTime) -> Option<Vec<u8>> {
        let hash = BuildHasherDefault::<DefaultHasher>::default().hash_one(&bytes);
        let before = self.given.replace((hash, at));
        before.is_none_or(|(old, _)| old != hash).then_some(bytes)
    }

    /// The `.blend` to convert, if one is newer than what shows and has been left alone for a while.
    fn wanted(&self, folder: &Path, exported: Option<SystemTime>) -> Option<Want> {
        let (blend, stamp, _) = newest(folder, "blend")?;
        let converted = self.converted.as_ref().map(|(at, _)| *at);
        let exported = exported.map(|at| at + CLEARLY);
        // Also of a `.glb` that is gone or being written anew.
        let given = self.given.map(|(_, at)| {
            if converted == Some(at) {
                at
            } else {
                at + CLEARLY
            }
        });
        let floor = [converted, exported, given].into_iter().flatten().max();
        let is_news = floor.is_none_or(|floor| stamp.0 > floor);
        // `out/model.blend` is found whatever its size.
        (is_news && stamp.1 <= LARGEST && is_still_for(stamp, SAVED)).then(|| Want {
            folder: folder.into(),
            blend,
            stamp,
            shown: self.given.map(|(_, at)| at),
        })
    }
}

/// A file, its stamp, and whether it is `out/model.<its extension>`.
type Found = (PathBuf, Stamp, bool);

/// `out/model.<extension>`, when there is one, which goes before every other; else the newest one.
fn newest(folder: &Path, extension: &str) -> Option<Found> {
    if let Some((path, stamp)) = named(folder, extension) {
        return Some((path, stamp, true));
    }
    let found = files(folder, extension, LARGEST).into_iter();
    let (path, stamp) = found.max_by_key(|(_, stamp)| *stamp)?;
    Some((path, stamp, false))
}

fn named(folder: &Path, extension: &str) -> Option<(PathBuf, Stamp)> {
    let out = folder.join("out");
    if is_link(folder) || is_link(&out) {
        return None;
    }
    let path = out.join("model").with_extension(extension);
    let data = fs::symlink_metadata(&path).ok()?;
    if !data.is_file() || is_reparse(&data) {
        return None;
    }
    Some((path, (data.modified().ok()?, data.len())))
}

/// Whether the viewer could show the GLB at `path`. None while it cannot be read, as when the build needs it.
fn shows(folder: &Path, path: &Path) -> Option<bool> {
    let mut file = open_within(folder, path)?;
    let length = file.handle().metadata().ok()?.len();
    if length > LARGEST {
        return Some(false);
    }
    can_show(&mut file, length).ok()
}

/// The GLB at `path`, open after its head, with that head and the length of all of it, if it is all there: the head says
/// how long it is.
fn begun(folder: &Path, path: &Path) -> Option<(Lent, Vec<u8>, u64)> {
    let mut file = open_within(folder, path)?;
    let length = file.handle().metadata().ok()?.len();
    if length > LARGEST {
        return None;
    }
    // The magic, the version and the length.
    let mut bytes = vec![0; 12];
    file.read_exact(&mut bytes).ok()?;
    let said = u32::from_le_bytes(*bytes[8..].first_chunk()?);
    let is_glb = bytes[..8] == *b"glTF\x02\0\0\0" && u64::from(said) == length;
    is_glb.then_some((file, bytes, length))
}

/// All of the GLB in the work folder `folder`, or none while it is not all there, or once `stop` says so. The file is
/// open only meanwhile.
pub(crate) fn whole(folder: &Path, path: &Path, stop: &AtomicBool) -> Option<Vec<u8>> {
    let (file, mut bytes, length) = begun(folder, path)?;
    bytes.reserve(length as usize);
    copy_until(stop, &mut file.take(length), &mut bytes)?;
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

    /// A new folder of this app for a conversion, which removes it.
    pub(crate) fn room(&self) -> Option<PathBuf> {
        let closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        if *closed {
            return None;
        }
        let room = self.folder.join(any_name());
        fs::create_dir_all(&room).ok()?;
        Some(room)
    }

    /// The file that the one app at work with Blender holds.
    pub(crate) fn turn(&self) -> PathBuf {
        self.folder.with_file_name("blender.lock")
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
pub(crate) fn any_name() -> String {
    format!("{:016x}", RandomState::new().hash_one(0))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A whole GLB with this JSON.
    fn file_of(json: &str) -> Vec<u8> {
        let word = |n: usize| (n as u32).to_le_bytes();
        let (length, text) = (word(20 + json.len()), word(json.len()));
        [
            b"glTF\x02\0\0\0",
            &length[..],
            &text,
            b"JSON",
            json.as_bytes(),
        ]
        .concat()
    }

    /// The JSON of a scene with one triangle, without the numbers, which the follower does not read.
    const TRIANGLE: &str = r#"{"scenes":[{"nodes":[0]}],"nodes":[{"children":[1]},{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"count":3}],"extras":""}"#;

    /// A GLB that can be shown, told from others by `content`.
    fn glb(content: &str) -> Vec<u8> {
        file_of(&TRIANGLE.replace(r#""""#, &format!(r#""{content}""#)))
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
            key: (PathBuf::new(), None),
            read: None,
            given: None,
            converted: None,
            checked: None,
        }
    }

    #[test]
    fn only_a_whole_model_that_is_no_longer_written_is_taken() {
        let folder = scratch("models-whole");
        let file = folder.join("out/model.glb");
        let (first, next) = (glb("first"), glb("the next one"));
        let mut models = follower();
        write(&file, &first, 60);
        assert_eq!(latest(&mut models, &folder), Some(first.clone()));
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
            assert_eq!(latest(&mut models, &folder), None, "{age}");
        }
        write(&file, &next, 0);
        assert_eq!(latest(&mut models, &folder), None);
        write(&file, &next, 2);
        assert_eq!(latest(&mut models, &folder), Some(next));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_same_bytes_again_are_no_new_model() {
        let folder = scratch("models-same");
        let file = folder.join("out/model.glb");
        let mut models = follower();
        write(&file, &glb("one"), 60);
        assert!(latest(&mut models, &folder).is_some());
        write(&file, &glb("one"), 30);
        assert_eq!(latest(&mut models, &folder), None);
        write(&file, &glb("two"), 20);
        assert_eq!(latest(&mut models, &folder), Some(glb("two")));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_named_model_goes_before_a_newer_other_one() {
        let folder = scratch("models-named");
        let mut models = follower();
        write(&folder.join("old.glb"), &glb("old"), 60);
        write(&folder.join("part.GLB"), &glb("part"), 30);
        assert_eq!(latest(&mut models, &folder), Some(glb("part")));
        // Written anew: the one before it is not shown in its place.
        write(&folder.join("part.GLB"), b"glTF", 20);
        assert_eq!(latest(&mut models, &folder), None);
        // Also one that is older than what was shown.
        write(&folder.join("out/model.glb"), &glb("model"), 40);
        write(&folder.join("part.GLB"), &glb("part anew"), 10);
        assert_eq!(latest(&mut models, &folder), Some(glb("model")));
        // And one that is being written anew keeps its place.
        write(&folder.join("out/model.glb"), b"glTF", 5);
        assert_eq!(latest(&mut models, &folder), None);
        fs::remove_dir_all(&folder).unwrap();
    }

    fn exported(models: &mut Models, folder: &Path) -> Option<SystemTime> {
        models.newest_glb(folder).map(|(_, (at, _), _)| at)
    }

    fn latest(models: &mut Models, folder: &Path) -> Option<Vec<u8>> {
        let glb = models.newest_glb(folder);
        models.latest(folder, glb)
    }

    /// When a file written `age` seconds ago was written.
    fn ago(file: &Path, age: u64) -> SystemTime {
        write(file, b"BLENDER", age);
        fs::metadata(file).unwrap().modified().unwrap()
    }

    #[test]
    fn the_newer_of_the_two_shows_and_an_older_one_never_comes_back() {
        let folder = scratch("models-newer");
        let (file, blend) = (folder.join("out/model.glb"), folder.join("out/model.blend"));
        let mut models = follower();
        write(&file, &glb("exported"), 500);
        assert_eq!(latest(&mut models, &folder), Some(glb("exported")));
        let saved = ago(&blend, 400);
        models.take(saved, glb("converted"));
        assert_eq!(latest(&mut models, &folder), Some(glb("converted")));
        // Given once. The older file stays away, also written anew, and while it is being written.
        assert_eq!(latest(&mut models, &folder), None);
        for bytes in [&b"glTF"[..], &glb("exported")] {
            write(&file, bytes, 450);
            assert_eq!(latest(&mut models, &folder), None);
        }
        // Unless the next look is asked for the latest.
        models.again();
        assert_eq!(latest(&mut models, &folder), Some(glb("converted")));
        write(&file, &glb("the next export"), 300);
        assert_eq!(latest(&mut models, &folder), Some(glb("the next export")));
        // Too late: it was saved before the model that shows was written.
        models.take(saved, glb("converted"));
        assert_eq!(latest(&mut models, &folder), None);
        models.again();
        assert_eq!(latest(&mut models, &folder), Some(glb("the next export")));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_a_blend_that_is_left_alone_and_clearly_newer_is_converted() {
        let folder = scratch("models-wanted");
        let mut models = follower();
        let wanted = |models: &mut Models| {
            let exported = exported(models, &folder);
            let want = models.wanted(&folder, exported);
            want.map(|want| want.blend)
        };
        // Not a backup, and not one of the pictures that the build was given.
        fs::create_dir(folder.join("refs")).unwrap();
        ago(&folder.join("refs/given.blend"), 100);
        ago(&folder.join("part.blend1"), 100);
        assert_eq!(wanted(&mut models), None);
        ago(&folder.join("part.blend"), 100);
        assert_eq!(wanted(&mut models), Some(folder.join("part.blend")));
        ago(&folder.join("out/model.blend"), 200);
        assert_eq!(wanted(&mut models), Some(folder.join("out/model.blend")));
        // Still being saved.
        ago(&folder.join("out/model.blend"), 2);
        assert_eq!(wanted(&mut models), None);
        // Saved just before the export, or just after it, as agents do.
        write(&folder.join("out/model.glb"), &glb("exported"), 100);
        assert!(latest(&mut models, &folder).is_some());
        for age in [110, 90] {
            ago(&folder.join("out/model.blend"), age);
            assert_eq!(wanted(&mut models), None, "{age}");
        }
        let saved = ago(&folder.join("out/model.blend"), 50);
        assert!(wanted(&mut models).is_some());
        // Not anew while what was made of it shows, but the next one, however soon.
        models.take(saved, glb("converted"));
        assert!(latest(&mut models, &folder).is_some());
        assert_eq!(wanted(&mut models), None);
        ago(&folder.join("out/model.blend"), 45);
        assert!(wanted(&mut models).is_some());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_glb_that_cannot_be_shown_neither_ends_nor_stops_a_conversion() {
        let folder = scratch("models-broken");
        let (file, blend) = (folder.join("out/model.glb"), folder.join("out/model.blend"));
        let mut models = follower();
        let saved = ago(&blend, 100);
        // All newer than the `.blend`: cut short, another file, and whole but too large.
        let cut = &glb("cut short")[..15];
        let length = (LARGEST as u32 + 1).to_le_bytes();
        let large = [b"glTF\x02\0\0\0", &length[..]].concat();
        // Whole, and nothing in it to draw: broken JSON, no mesh, one that the scene does not reach, one without
        // positions, one of lines.
        let nothing = [
            TRIANGLE.replace("]}", "]"),
            TRIANGLE.replace(r#""mesh":0"#, r#""name":"empty""#),
            TRIANGLE.replace(r#""children":[1]"#, r#""children":[]"#),
            TRIANGLE.replace("POSITION", "NORMAL"),
            TRIANGLE.replace(r#"0}}]"#, r#"0},"mode":1}]"#),
        ];
        let nothing = nothing.map(|json| file_of(&json));
        let mut broken: Vec<(&[u8], Option<u64>)> = vec![
            (cut, None),
            (b"not a model", None),
            (&large, Some(LARGEST + 1)),
        ];
        broken.extend(nothing.iter().map(|bytes| (&bytes[..], None)));
        for (age, (bytes, size)) in (40..).zip(broken) {
            write(&file, bytes, age);
            if let Some(size) = size {
                let grown = File::options().write(true).open(&file).unwrap();
                grown.set_len(size).unwrap();
            }
            // What ends a conversion.
            let exported = exported(&mut models, &folder);
            assert_eq!(exported, None, "{age}");
            assert!(models.wanted(&folder, exported).is_some());
        }
        // The answer is kept for the file as it was: it is not looked into anew.
        write(&file, &glb("whole"), 30);
        let at = exported(&mut models, &folder).unwrap();
        fs::write(&file, vec![0; glb("whole").len()]).unwrap();
        let written = File::options().write(true).open(&file).unwrap();
        written.set_modified(at).unwrap();
        drop(written);
        assert_eq!(exported(&mut models, &folder), Some(at));
        fs::remove_file(&file).unwrap();
        models.take(saved, glb("converted"));
        assert_eq!(latest(&mut models, &folder), Some(glb("converted")));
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
