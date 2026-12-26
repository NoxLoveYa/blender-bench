//! What may be read of the work folder of a build at work. Its agent and Blender write there at any time, and nothing
//! here may disturb them.

use std::collections::VecDeque;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::files::is_link;
use crate::lent::Lent;
use crate::listing::Entry;
use crate::runner::{check_links, noted_work};

/// Copies of frozen files: nothing in them was made by the build.
const FROZEN: [&str; 3] = ["refs", ".claude", ".agents"];
const DEPTH: u32 = 4;
const ENTRIES: usize = 5000;
/// How often a folder is listed at once while changes in it cut its listing short.
const TRIES: usize = 5;
/// How long a file has not changed before it is taken: a younger one may still be written.
const STILL: Duration = Duration::from_secs(1);

/// When a file was written and how long it is: another of either is another file.
pub type Stamp = (SystemTime, u64);

/// The work folder of the run in `run`, when it has one that may be looked into: only its own, and through no link on
/// the way to it.
pub fn work_folder(run: &Path) -> Option<PathBuf> {
    let folder = noted_work(run).ok()??;
    check_links(&folder).ok()?;
    Some(folder)
}

pub fn is_still(stamp: Stamp) -> bool {
    is_still_for(stamp, STILL)
}

/// Whether the file has not changed for this long.
pub fn is_still_for((written, _): Stamp, time: Duration) -> bool {
    written.elapsed().is_ok_and(|age| age >= time)
}

/// The one way to open a file or folder of a build: only if `path` is below the work folder `folder` by its text, and
/// through no link, also none that has taken a place since it was found. Given back when the build needs it.
pub fn open_within(folder: &Path, path: &Path) -> Option<Lent> {
    // The work folder, its parent and the work root are taken by their names: none of them may be a link.
    let above = folder.ancestors().nth(3)?;
    let own = folder.strip_prefix(above).ok()?;
    Lent::open(above, &own.join(below(folder, path)?))
}

/// What leads from `folder` to `path`, by the text alone; none if `path` does not begin as `folder`. Whatever the case
/// of the letters: what is opened is spelled as `folder` is, so that folders that differ only in it are two.
pub fn below<'a>(folder: &Path, path: &'a Path) -> Option<&'a Path> {
    let lower = |part: Component| part.as_os_str().to_string_lossy().to_lowercase();
    let mut parts = path.components();
    for own in folder.components() {
        if lower(parts.next()?) != lower(own) {
            return None;
        }
    }
    Some(parts.as_path())
}

/// The files of the folder with this extension that have `largest` bytes at most. No link is followed, the folder
/// itself included. One may have taken the place of a folder since: whoever reads a file opens it with `open_within`.
pub fn files(folder: &Path, extension: &str, largest: u64) -> Vec<(PathBuf, Stamp)> {
    let mut found = Vec::new();
    if is_link(folder) {
        return found;
    }
    // The upper folders first, so that a large tree further down does not use up the entries.
    let mut folders = VecDeque::from([(folder.to_path_buf(), 0)]);
    let mut entries = 0;
    while entries < ENTRIES
        && let Some((listed, depth)) = folders.pop_front()
    {
        let listing: Vec<Entry> = settled(|| {
            // Held only while it is listed, through the handle that was opened.
            let mut held = open_within(folder, &listed)?;
            Some(held.list(ENTRIES - entries))
        });
        entries += listing.len();
        for entry in listing {
            if entry.is_link()
                || FROZEN
                    .iter()
                    .any(|frozen| entry.name.eq_ignore_ascii_case(frozen))
            {
                continue;
            }
            let path = listed.join(&entry.name);
            if entry.is_folder() {
                if depth < DEPTH {
                    folders.push_back((path, depth + 1));
                }
            } else if entry.length <= largest
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(extension))
            {
                found.push((path, (entry.written, entry.length)));
            }
        }
    }
    found
}

/// A listing that was cut short says nothing: `list` is asked again at once until it gives a whole one. Of a folder that
/// changes all the time none is: then the longest of a few counts, so that something shows of it.
fn settled<T>(mut list: impl FnMut() -> Option<(Vec<T>, bool)>) -> Vec<T> {
    let mut longest = Vec::new();
    for _ in 0..TRIES {
        match list() {
            Some((found, true)) => return found,
            Some((found, false)) if found.len() > longest.len() => longest = found,
            _ => {}
        }
    }
    longest
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Read as _;
    use std::process::Command;

    use super::*;

    #[test]
    fn folders_that_differ_only_in_case_are_two() {
        let base = std::env::temp_dir().join(format!("bench-case-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let parent = base.join("root/parent");
        fs::create_dir_all(&parent).unwrap();
        let set = Command::new("fsutil")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&parent)
            .arg("enable")
            .output()
            .unwrap();
        // Not every Windows can make such folders.
        if set.status.success() {
            for name in ["work", "WORK"] {
                fs::create_dir(parent.join(name)).unwrap();
                fs::write(parent.join(name).join("a.png"), name).unwrap();
            }
            let mut text = String::new();
            let mut lent = open_within(&parent.join("work"), &parent.join("WORK/a.png")).unwrap();
            lent.read_to_string(&mut text).unwrap();
            assert_eq!(text, "work");
        }
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_listing_that_was_cut_short_is_made_anew_until_one_is_whole() {
        let mut lists = [Some((vec![1, 2], false)), None, Some((vec![1, 2, 3], true))].into_iter();
        assert_eq!(settled(|| lists.next().unwrap()), [1, 2, 3]);
        // Never whole: what there is, after a few tries.
        let mut asked = 0;
        let found = settled(|| {
            asked += 1;
            Some((vec![0; [1, 3, 2][asked % 3]], false))
        });
        assert_eq!((found.len(), asked), (3, TRIES));
    }
}
