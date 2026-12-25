//! What may be read of the work folder of a build at work. Its agent and Blender write there at any time, and nothing
//! here may disturb them.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::files::{is_link, is_reparse};
use crate::runner::{check_links, noted_work};

/// Copies of frozen files: nothing in them was made by the build.
const FROZEN: [&str; 3] = ["refs", ".claude", ".agents"];
const DEPTH: u32 = 4;
const ENTRIES: usize = 5000;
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

pub fn is_still((written, _): Stamp) -> bool {
    written.elapsed().is_ok_and(|age| age >= STILL)
}

/// The files of the folder with this extension that have `largest` bytes at most. No link is followed, the folder
/// itself included.
pub fn files(folder: &Path, extension: &str, largest: u64) -> Vec<(PathBuf, Stamp)> {
    let mut found = Vec::new();
    if is_link(folder) {
        return found;
    }
    // The upper folders first, so that a large tree further down does not use up the entries.
    let mut folders = VecDeque::from([(folder.to_path_buf(), 0)]);
    let mut entries = 0;
    while let Some((folder, depth)) = folders.pop_front() {
        let Ok(listing) = fs::read_dir(folder) else {
            continue;
        };
        for entry in listing.flatten() {
            entries += 1;
            if entries > ENTRIES {
                return found;
            }
            let name = entry.file_name();
            // Of the listing: no file is opened for it.
            let Ok(data) = entry.metadata() else {
                continue;
            };
            if is_reparse(&data)
                || FROZEN
                    .iter()
                    .any(|frozen| name.eq_ignore_ascii_case(frozen))
            {
                continue;
            }
            let path = entry.path();
            if data.is_dir() {
                if depth < DEPTH {
                    folders.push_back((path, depth + 1));
                }
            } else if data.len() <= largest
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(extension))
                && let Ok(written) = data.modified()
            {
                found.push((path, (written, data.len())));
            }
        }
    }
    found
}
