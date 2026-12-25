//! What may be read of the work folder of a build at work. Its agent and Blender write there at any time, and nothing
//! here may disturb them.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::files::{final_path, is_link, is_reparse, real_path};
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

pub fn is_still(stamp: Stamp) -> bool {
    is_still_for(stamp, STILL)
}

/// Whether the file has not changed for this long.
pub fn is_still_for((written, _): Stamp, time: Duration) -> bool {
    written.elapsed().is_ok_and(|age| age >= time)
}

/// Opens the file or folder at `path` to read it, only if the open handle says that it lies in the work folder
/// `folder`: since it was found, a link may have taken its place, or that of a folder above it. Shared for all.
pub fn open_within(folder: &Path, path: &Path) -> Option<File> {
    // Lets a folder be opened too.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let file = File::options()
        .read(true)
        .custom_flags(BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    // The work folder, its parent and the work root are taken by their names: none of them may be a link.
    let above = folder.ancestors().nth(3)?;
    let names = folder.strip_prefix(above).ok()?.to_str()?;
    let own = format!("{}\\{}", real_path(above), names.to_lowercase());
    let real = final_path(&file)?;
    let below = real.strip_prefix(&own)?;
    (below.is_empty() || below.starts_with('\\')).then_some(file)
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
    while let Some((listed, depth)) = folders.pop_front() {
        if open_within(folder, &listed).is_none() {
            continue;
        }
        let Ok(listing) = fs::read_dir(listed) else {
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
