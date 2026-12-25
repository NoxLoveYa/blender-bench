//! The latest render that a build at work made for itself, read from its work folder. Nothing that leaves this file
//! tells whose it is.

use std::cmp::Reverse;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::Run;
use crate::files::{is_link, is_reparse};
use crate::runner::{check_links, noted_work};

/// Copies of frozen files: nothing in them is a render of the build.
const FROZEN: [&str; 3] = ["refs", ".claude", ".agents"];
const DEPTH: u32 = 4;
const ENTRIES: usize = 5000;
const LARGEST: u64 = 32 << 20;
/// Those of 8K. A small file can claim far more, and whoever shows it would have to hold them all.
const MOST_PIXELS: u64 = 7680 * 4320;
/// Blender writes its texts before the picture data, well within this.
const HEAD: u64 = 16 << 10;
/// How long a file has not changed before it is taken: a younger one may still be written.
const STILL: Duration = Duration::from_secs(1);
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const END: &[u8] = b"\0\0\0\0IEND\xae\x42\x60\x82";

/// When a file was written and how long it is: another of either is another picture.
type Stamp = (SystemTime, u64);

/// Follows the renders that a build at work makes for itself.
pub struct Renders {
    run: PathBuf,
    /// Whether a file is a render, as read at that stamp, so that its head is read once per change.
    heads: HashMap<PathBuf, (Stamp, bool)>,
    given: Option<(PathBuf, Stamp)>,
}

impl Renders {
    pub fn new(run: &Run) -> Self {
        Self {
            run: run.dir.clone(),
            heads: HashMap::new(),
            given: None,
        }
    }

    /// The bytes of the latest one (a PNG), only when it is another than at the last look.
    pub fn look(&mut self) -> Option<Vec<u8>> {
        // Only the run's own folder, and through no link on the way to it.
        let folder = noted_work(&self.run).ok()??;
        check_links(&folder).ok()?;
        self.latest(&folder)
    }

    fn latest(&mut self, folder: &Path) -> Option<Vec<u8>> {
        let mut found = pictures(folder);
        found.sort_by_key(|(_, stamp)| Reverse(*stamp));
        let (path, stamp) = found
            .into_iter()
            .find(|(path, stamp)| self.is_render(path, *stamp))?;
        // An older one is no news: the latest is being written anew, or is gone.
        if let Some((given, at)) = &self.given
            && (at.0 > stamp.0 || (*given == path && *at == stamp))
        {
            return None;
        }
        if !stamp.0.elapsed().is_ok_and(|age| age >= STILL) {
            return None;
        }
        // Its head was read before: it may have been written anew since.
        let bytes = whole(&path).filter(|bytes| has_sane_size(bytes))?;
        self.given = Some((path, stamp));
        Some(bytes)
    }

    fn is_render(&mut self, path: &Path, stamp: Stamp) -> bool {
        if let Some(&(at, render)) = self.heads.get(path)
            && at == stamp
        {
            return render;
        }
        let mut head = Vec::new();
        // One that cannot be read now is looked at again.
        if File::open(path)
            .and_then(|file| file.take(HEAD).read_to_end(&mut head))
            .is_err()
        {
            return false;
        }
        let render = has_render_time(&head) && has_sane_size(&head);
        self.heads.insert(path.to_path_buf(), (stamp, render));
        render
    }
}

/// The PNGs of the folder that are small enough. No link is followed, the folder itself included.
fn pictures(folder: &Path) -> Vec<(PathBuf, Stamp)> {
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
            } else if data.len() <= LARGEST
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                && let Ok(written) = data.modified()
            {
                found.push((path, (written, data.len())));
            }
        }
    }
    found
}

/// Whether the PNG says how long its render took, as those of Blender do and textures and contact sheets do not.
fn has_render_time(head: &[u8]) -> bool {
    let Some(mut rest) = head.strip_prefix(SIGNATURE) else {
        return false;
    };
    // A chunk is its length, its type, its data and a checksum.
    while let Some((&[a, b, c, d, ref kind @ ..], data)) = rest.split_first_chunk::<8>() {
        if kind == b"IDAT" {
            break;
        }
        if kind == b"tEXt" && data.starts_with(b"RenderTime\0") {
            return true;
        }
        let length = u32::from_be_bytes([a, b, c, d]) as usize;
        let Some(next) = data.get(length.saturating_add(4)..) else {
            break;
        };
        rest = next;
    }
    false
}

/// Whether the PNG says that it has no more than `MOST_PIXELS`, which its first chunk does.
fn has_sane_size(head: &[u8]) -> bool {
    let size = || {
        let header = head.strip_prefix(SIGNATURE)?.get(4..16)?;
        let (width, height) = header.strip_prefix(b"IHDR")?.split_first_chunk()?;
        let height = height.first_chunk()?;
        Some(u64::from(u32::from_be_bytes(*width)) * u64::from(u32::from_be_bytes(*height)))
    };
    size().is_some_and(|pixels| pixels <= MOST_PIXELS)
}

/// All of the PNG, or none while it is not all there. The file is open only meanwhile, and shared for all.
fn whole(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(LARGEST)
        .read_to_end(&mut bytes)
        .ok()?;
    bytes.ends_with(END).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn chunk(kind: &str, data: &[u8]) -> Vec<u8> {
        let length = (data.len() as u32).to_be_bytes();
        // No checksum: nothing here reads it.
        [&length[..], kind.as_bytes(), data, &[0; 4]].concat()
    }

    fn png(key: &str) -> Vec<u8> {
        let text = [key.as_bytes(), b"\x0000:01.00"].concat();
        [
            SIGNATURE,
            &chunk("IHDR", &[0; 13]),
            &chunk("tEXt", &text),
            &chunk("IDAT", b"x"),
            END,
        ]
        .concat()
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("bench-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// A file that was written `age` seconds ago.
    fn write(file: &Path, bytes: &[u8], age: u64) {
        fs::write(file, bytes).unwrap();
        let at = SystemTime::now() - Duration::from_secs(age);
        let written = File::options().write(true).open(file).unwrap();
        written.set_modified(at).unwrap();
    }

    fn follower() -> Renders {
        Renders {
            run: PathBuf::new(),
            heads: HashMap::new(),
            given: None,
        }
    }

    #[test]
    fn only_a_render_of_the_build_is_taken() {
        let late = [
            SIGNATURE,
            &chunk("IDAT", b"x"),
            &chunk("tEXt", b"RenderTime\x001"),
            END,
        ];
        assert!(has_render_time(&png("RenderTime")));
        assert!(!has_render_time(&png("Software")));
        assert!(!has_render_time(&late.concat()));
        assert!(!has_render_time(&png("RenderTime")[..20]));

        let folder = scratch("renders-kind");
        fs::create_dir_all(folder.join("refs")).unwrap();
        fs::create_dir_all(folder.join("out/turn")).unwrap();
        write(&folder.join("out/turn/0.PNG"), &png("RenderTime"), 60);
        write(&folder.join("out/texture.png"), &png("Software"), 30);
        write(&folder.join("refs/front.png"), &png("RenderTime"), 10);
        assert_eq!(follower().latest(&folder), Some(png("RenderTime")));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_render_that_is_still_written_is_waited_for() {
        let folder = scratch("renders-wait");
        let (old, new) = (folder.join("old.png"), folder.join("new.png"));
        let render = png("RenderTime");
        let mut renders = follower();
        write(&old, &render, 60);
        write(&new, &render[..render.len() - 1], 5);
        assert_eq!(renders.latest(&folder), None);
        write(&new, &render, 0);
        assert_eq!(renders.latest(&folder), None);
        write(&new, &render, 2);
        assert_eq!(renders.latest(&folder), Some(render));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_render_is_given_once_and_again_when_it_is_rendered_anew() {
        let folder = scratch("renders-again");
        let file = folder.join("view.png");
        let render = png("RenderTime");
        let mut renders = follower();
        write(&folder.join("first.png"), &render, 60);
        write(&file, &render, 30);
        assert_eq!(renders.latest(&folder), Some(render.clone()));
        assert_eq!(renders.latest(&folder), None);
        // Emptied to be written anew: the one before it is not shown in its place.
        write(&file, b"", 0);
        assert_eq!(renders.latest(&folder), None);
        write(&file, &render, 10);
        assert_eq!(renders.latest(&folder), Some(render));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_render_of_absurd_size_is_not_taken() {
        let sized = |width: u32, height: u32| {
            let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
            let header = [&size[..], &[8, 6, 0, 0, 0]].concat();
            [
                SIGNATURE,
                &chunk("IHDR", &header),
                &chunk("tEXt", b"RenderTime\x0000:01.00"),
                &chunk("IDAT", b"x"),
                END,
            ]
            .concat()
        };
        let folder = scratch("renders-huge");
        let mut renders = follower();
        write(&folder.join("huge.png"), &sized(60_000, 60_000), 30);
        assert_eq!(renders.latest(&folder), None);
        // As large as 8K is still one.
        write(&folder.join("large.png"), &sized(7680, 4320), 20);
        assert_eq!(renders.latest(&folder), Some(sized(7680, 4320)));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn renders_behind_a_link_are_not_read() {
        let base = scratch("renders-link");
        let (folder, elsewhere) = (base.join("work"), base.join("elsewhere"));
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        write(&elsewhere.join("secret.png"), &png("RenderTime"), 30);
        for link in [folder.join("out"), base.join("linked")] {
            let made = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([&link, &elsewhere])
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        assert_eq!(follower().latest(&folder), None);
        assert_eq!(follower().latest(&base.join("linked")), None);
        fs::remove_dir(folder.join("out")).unwrap();
        fs::remove_dir(base.join("linked")).unwrap();
        fs::remove_dir_all(&base).unwrap();
    }
}
