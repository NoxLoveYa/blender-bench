//! The textures of a conversion. `convert.py` says which files the images of the `.blend` want, the app copies those of
//! the work folder into the script's room, and the script opens no file of the build. Both say it in a file that is
//! renamed into place once it is complete.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::files::{final_path, plain};
use crate::lent::copy_until;
use crate::written::{below, open_within};

/// Bytes of one texture that are copied.
const LARGEST: u64 = 256 << 20;
/// And of all of one conversion, also what was read for copies that failed.
const TOGETHER: u64 = 512 << 20;
/// Bytes of a request that are read, and paths of it that are looked at. What is beyond gets no texture.
const REQUEST: u64 = 4 << 20;
const PATHS: usize = 4096;

/// What is told of each file that is opened, or was not: its path, and where what was opened really is.
type Note<'a> = &'a mut dyn FnMut(&Path, Option<String>);

/// Answers the script of `room` once it has asked, for the build with the work folder `work`; true when it has.
pub fn answer(work: &Path, room: &Path, stop: &AtomicBool, note: Note) -> bool {
    let Ok(request) = File::open(room.join("wanted.json")) else {
        return false;
    };
    let mut wanted = Vec::new();
    if request.take(REQUEST).read_to_end(&mut wanted).is_err() {
        return false;
    }
    // One that was cut off is no JSON: then nothing gets a texture.
    let mut wanted: Vec<String> = serde_json::from_slice(&wanted).unwrap_or_default();
    wanted.truncate(PATHS);
    let copies = copy_all(work, &wanted, room, stop, (LARGEST, TOGETHER), note);
    let part = room.join("copied.part");
    // Without an answer the conversion fails at its limit.
    if let Ok(copies) = serde_json::to_vec(&copies)
        && fs::write(&part, copies).is_ok()
    {
        let _ = fs::rename(part, room.join("copied.json"));
    }
    true
}

/// For each path the name of its copy in `room`, none if there is none. `largest` and `together`: the bytes of one and
/// of all at most.
fn copy_all(
    work: &Path,
    wanted: &[String],
    room: &Path,
    stop: &AtomicBool,
    (largest, together): (u64, u64),
    note: Note,
) -> Vec<Option<String>> {
    // Blender may also write a path with the links above the work root resolved.
    let resolved = work.ancestors().nth(3).and_then(|above| {
        let real = fs::canonicalize(above).ok()?;
        let real = plain(&real.to_string_lossy());
        Some(Path::new(&real).join(work.strip_prefix(above).ok()?))
    });
    let mut left = together;
    let mut copy_one = |(number, path): (usize, &String)| {
        if stop.load(Ordering::SeqCst) {
            return None;
        }
        let path = Path::new(path);
        let rest =
            below(work, path).or_else(|| resolved.as_ref().and_then(|work| below(work, path)))?;
        let mut name = Path::new(&number.to_string()).to_path_buf();
        if let Some(extension) = rest.extension() {
            name.set_extension(extension);
        }
        let (from, to) = (work.join(rest), room.join(&name));
        // The build may need it meanwhile: then once more.
        (0..2).find_map(|_| copy(work, &from, &to, stop, largest.min(left), &mut left, note))?;
        name.into_os_string().into_string().ok()
    };
    wanted.iter().enumerate().map(&mut copy_one).collect()
}

/// Copies a file of the build, `most` bytes at most, and takes what it read from `left`. Nothing is at `to` unless all
/// of it is.
fn copy(
    work: &Path,
    from: &Path,
    to: &Path,
    stop: &AtomicBool,
    most: u64,
    left: &mut u64,
    note: Note,
) -> Option<()> {
    let lent = open_within(work, from);
    note(from, lent.as_ref().and_then(|l| final_path(l.handle())));
    let lent = lent?;
    if lent.handle().metadata().ok()?.len() > most {
        return None;
    }
    let mut file = File::create(to).ok()?;
    // One byte more, to see that it has grown.
    let mut rest = lent.take(most + 1);
    let copied = copy_until(stop, &mut rest, &mut file);
    *left = left.saturating_sub(most + 1 - rest.limit());
    // Given back before the copy is closed or removed, which takes a while.
    drop(rest);
    let copied = copied.filter(|&length| length <= most);
    if copied.is_none() {
        drop(file);
        let _ = fs::remove_file(to);
    }
    copied.map(drop)
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::path::PathBuf;
    use std::process::Command;

    use super::*;

    /// `base/root/parent/work`, with `base/outside/secret.png` beside it.
    fn scratch(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("bench-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let work = base.join("root/parent/work");
        fs::create_dir_all(work.join("out")).unwrap();
        fs::create_dir_all(base.join("room")).unwrap();
        fs::create_dir_all(base.join("outside")).unwrap();
        fs::write(base.join("outside/secret.png"), b"secret").unwrap();
        (base, work)
    }

    fn text(path: PathBuf) -> String {
        path.to_str().unwrap().to_owned()
    }

    /// The copies, and the paths that were opened or tried.
    fn copies(
        base: &Path,
        work: &Path,
        wanted: &[String],
        limits: (u64, u64),
    ) -> (Vec<Option<String>>, Vec<PathBuf>) {
        let mut tried = Vec::new();
        let stop = AtomicBool::new(false);
        let room = base.join("room");
        let copies = copy_all(work, wanted, &room, &stop, limits, &mut |path, _| {
            tried.push(path.to_path_buf());
        });
        (copies, tried)
    }

    #[test]
    fn a_path_that_is_not_below_the_work_folder_by_its_text_is_not_opened() {
        let (base, work) = scratch("textures-text");
        fs::write(work.join("out/skin.png"), b"skin").unwrap();
        let secret = text(base.join("outside/secret.png"));
        let skin = text(work.join("out/skin.png"));
        let wanted = [
            secret.clone(),
            format!(r"\\?\{secret}"),
            format!(r"\\.\{secret}"),
            text(work.join(r"out\..\..\..\..\outside\secret.png")),
            r"\\localhost\no-such-share\secret.png".into(),
            r"Q:\outside\secret.png".into(),
            r"outside\secret.png".into(),
            format!("{skin}:stream"),
            format!("{skin}::$DATA"),
        ];
        let (copies, tried) = copies(&base, &work, &wanted, (100, 100));
        assert_eq!(copies, vec![None; wanted.len()]);
        // Streams are below it by their text: refused at the open, which looks at nothing else.
        assert!(
            tried.iter().all(|path| path.starts_with(&work)),
            "{tried:?}"
        );
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn only_so_much_is_copied_of_one_and_of_all() {
        let (base, work) = scratch("textures-much");
        let wanted: Vec<_> = [4, 11, 8, 8]
            .iter()
            .enumerate()
            .map(|(number, &length)| {
                let file = work.join(format!("out/{number}.png"));
                fs::write(&file, vec![b'x'; length]).unwrap();
                text(file)
            })
            .collect();
        let (copies, _) = copies(&base, &work, &wanted, (10, 15));
        let some = |name: &str| Some(name.to_owned());
        assert_eq!(copies, [some("0.png"), None, some("2.png"), None]);
        // Nothing is left of those that were not taken.
        assert_eq!(fs::read_dir(base.join("room")).unwrap().count(), 2);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn what_is_read_for_a_copy_that_fails_counts_too() {
        let (base, work) = scratch("textures-failed");
        let wanted = ["a", "b"].map(|name| {
            let file = work.join(format!("out/{name}.png"));
            fs::write(&file, [b'x'; 8]).unwrap();
            text(file)
        });
        // The first copy cannot be written, at neither try: all bytes of its place are locked.
        let taken = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(3)
            .open(base.join("room/0.png"))
            .unwrap();
        taken.lock().unwrap();
        let (copies, _) = copies(&base, &work, &wanted, (10, 20));
        // Two reads of 8 leave no room for the second.
        assert_eq!(copies, [None, None]);
        drop(taken);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_request_is_looked_at_only_so_far() {
        let (base, work) = scratch("textures-request");
        fs::write(work.join("out/skin.png"), b"skin").unwrap();
        let skin = text(work.join("out/skin.png"));
        let room = base.join("room");
        let ask = |request: String| -> Vec<Option<String>> {
            fs::write(room.join("wanted.json"), request).unwrap();
            let stop = AtomicBool::new(false);
            assert!(answer(&work, &room, &stop, &mut |_, _| {}));
            serde_json::from_slice(&fs::read(room.join("copied.json")).unwrap()).unwrap()
        };
        // One path more than are looked at, and a request that is longer than is read.
        let many = serde_json::to_string(&vec!["none"; 4097]).unwrap();
        assert_eq!(ask(many).len(), 4096);
        let long = format!("{}[{skin:?}]", " ".repeat(4 << 20));
        assert!(ask(long).is_empty());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_path_with_the_links_above_the_work_root_resolved_is_copied_too() {
        let (base, work) = scratch("textures-resolved");
        fs::write(work.join("out/skin.png"), b"skin").unwrap();
        // The app is told of the work folder through a junction, above the work root.
        let linked = base.join("linked");
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&linked, &base])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let told = linked.join("root/parent/work");
        let real = PathBuf::from(plain(&fs::canonicalize(&work).unwrap().to_string_lossy()));
        let wanted = [&told, &real].map(|work| text(work.join(r"out\skin.png")));
        let (copies, _) = copies(&base, &told, &wanted, (100, 100));
        let some = |name: &str| Some(name.to_owned());
        assert_eq!(copies, [some("0.png"), some("1.png")]);
        fs::remove_dir(&linked).unwrap();
        fs::remove_dir_all(&base).unwrap();
    }
}
