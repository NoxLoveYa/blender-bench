//! JSON and folders on disk.

use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Result;

/// For `map_err`: an error that names the file or folder.
pub fn at(path: &Path) -> impl Fn(io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path).map_err(at(path))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn json<T: Serialize>(path: &Path, value: &T) -> Result<String> {
    serde_json::to_string_pretty(value).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_text(path, &json(path, value)?)
}

/// As `write_json`, but never over a file that is there, also when two write it at once.
pub fn write_new_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let temporary = path.with_extension(format!("{}.new", std::process::id()));
    fs::write(&temporary, json(path, value)?).map_err(at(&temporary))?;
    let linked = fs::hard_link(&temporary, path);
    let _ = fs::remove_file(&temporary);
    linked.map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => format!("{} is there already", path.display()),
        _ => at(path)(e),
    })
}

/// Writes under another name, then renames, so that a reader never sees half a file.
pub fn write_text(path: &Path, text: &str) -> Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, text).map_err(at(&temporary))?;
    let mut tries = 0;
    loop {
        match fs::rename(&temporary, path) {
            Ok(()) => return Ok(()),
            // A virus scanner can hold the old file for a moment.
            Err(e) if tries == 20 => return Err(at(path)(e)),
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
        tries += 1;
    }
}

/// The entries of a folder by name; none when the folder does not exist.
pub fn entries(folder: &Path) -> Result<Vec<PathBuf>> {
    let found = match fs::read_dir(folder) {
        Ok(found) => found,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(at(folder)(e)),
    };
    let mut paths = found
        .map(|entry| entry.map(|e| e.path()).map_err(at(folder)))
        .collect::<Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

/// Copies a folder and all in it, without Python's caches. Links are not followed.
pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).map_err(at(to))?;
    for entry in fs::read_dir(from).map_err(at(from))? {
        let entry = entry.map_err(at(from))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type().map_err(at(&source))?;
        if kind.is_dir() && entry.file_name() != "__pycache__" {
            copy_dir(&source, &target)?;
        } else if kind.is_file() {
            // A scanner can hold a file for a moment.
            patiently(|| fs::copy(&source, &target)).map_err(at(&source))?;
        }
    }
    Ok(())
}

/// Whether it is a junction, a symlink or another reparse point: what is behind it is somewhere else.
pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| is_reparse(&m))
}

/// `is_link` of what was looked up already, as by a listing.
pub fn is_reparse(found: &fs::Metadata) -> bool {
    const REPARSE_POINT: u32 = 0x400;
    found.file_attributes() & REPARSE_POINT != 0
}

/// The files and folders that `ours` picks by name, in `folder` and at most `depth` folders below it, but not below a
/// picked one. `folder` itself and all below it: no link is followed or picked.
pub fn find_named(
    folder: &Path,
    depth: u32,
    ours: &dyn Fn(&str, bool) -> bool,
) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    if is_link(folder) {
        return Ok(found);
    }
    for path in entries(folder)? {
        if is_link(&path) {
            continue;
        }
        let is_dir = path.is_dir();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if ours(&name, is_dir) {
            found.push(path);
        } else if is_dir && depth > 0 {
            found.extend(find_named(&path, depth - 1, ours)?);
        }
    }
    Ok(found)
}

/// Removes a file, or a folder with all in it; of a link only the link. What is not there is no error.
pub fn remove_whole(path: &Path) -> Result<()> {
    let removed = patiently(|| {
        let found = fs::symlink_metadata(path)?;
        match (found.is_dir(), is_reparse(&found)) {
            (true, false) => fs::remove_dir_all(path),
            // A junction is removed as a folder is, and a link to a folder says that it is none.
            (_, true) => fs::remove_file(path).or_else(|_| fs::remove_dir(path)),
            (false, false) => fs::remove_file(path),
        }
    });
    match removed {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(at(path)(e)),
        _ => Ok(()),
    }
}

/// Removes a folder if it is empty. One with something in it, a link or one that is not there stays as it is.
pub fn remove_empty(folder: &Path) -> Result<()> {
    if is_link(folder) {
        return Ok(());
    }
    match fs::remove_dir(folder) {
        Err(e)
            if !matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Err(at(folder)(e))
        }
        _ => Ok(()),
    }
}

/// With `\\` for every slash and without the extended prefix.
pub fn plain(path: &str) -> String {
    let path = path.replace('/', "\\");
    if let Some(share) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    path.strip_prefix(r"\\?\").unwrap_or(&path).into()
}

/// The real name of what is there, with what is gone added as written, in lower case.
pub fn real_path(path: &Path) -> String {
    let path = PathBuf::from(plain(&path.to_string_lossy()));
    let found = path.ancestors().find_map(|there| {
        let real = fs::canonicalize(there).ok()?;
        Some(real.join(path.strip_prefix(there).ok()?))
    });
    plain(&found.unwrap_or(path).to_string_lossy())
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Again for a moment while it fails for another reason than something that is not there, as when a virus scanner
/// holds a file.
pub fn patiently<T>(mut act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..20 {
        match act() {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
    act()
}

/// Renames a folder, or copies it when it goes to another drive. A link in its place is left where it is: the copy
/// would go through it.
pub fn move_dir(from: &Path, to: &Path) -> Result<()> {
    if is_link(from) || fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // `from` goes only once all of it is copied, so that a try that failed is made again in full.
    copy_dir(from, to)?;
    patiently(|| fs::remove_dir_all(from)).map_err(at(from))
}
