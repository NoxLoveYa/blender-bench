//! Pictures from disk, scaled to the size they are shown at, and the ones kept in memory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use image::RgbaImage;
use image::imageops::{self, FilterType};
use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};

use crate::source::Source;

/// The 36 frames of four results at their full 512 px are 151 MB; a little more for the small ones.
const MOST_BYTES: usize = 176 << 20;

/// A picture that fits into this many pixels of the screen.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Want {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Its ground goes on around it to the whole size, for a place that would crop it.
    pub padded: bool,
}

/// As it comes from a thread.
pub struct Loaded {
    pixels: SharedPixelBuffer<Rgba8Pixel>,
    ground: Color,
}

/// On the UI thread.
#[derive(Clone, Default, PartialEq)]
pub struct Shown {
    pub image: Image,
    /// The colour of its corner, to go on with where the place is wider than the picture.
    pub ground: Color,
}

/// `None` for a picture that is not there or cannot be read.
pub fn load(source: &dyn Source, want: &Want) -> Option<Loaded> {
    let picture = source
        .picture(&want.path, want.width.min(want.height))
        .ok()?;
    let (width, height) = picture.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let scale = (want.width as f32 / width as f32).min(want.height as f32 / height as f32);
    let picture = if scale < 1.0 {
        let to = |side: u32| ((side as f32 * scale).round() as u32).max(1);
        imageops::resize(&picture, to(width), to(height), FilterType::Triangle)
    } else {
        picture
    };
    let corner = *picture.get_pixel(0, 0);
    let picture = if want.padded {
        let mut whole = RgbaImage::from_pixel(want.width, want.height, corner);
        let middle = |all: u32, part: u32| i64::from(all.saturating_sub(part) / 2);
        let at = (
            middle(want.width, picture.width()),
            middle(want.height, picture.height()),
        );
        imageops::overlay(&mut whole, &picture, at.0, at.1);
        whole
    } else {
        picture
    };
    let [r, g, b, a] = corner.0;
    let (width, height) = picture.dimensions();
    Some(Loaded {
        pixels: SharedPixelBuffer::clone_from_slice(picture.as_raw(), width, height),
        ground: Color::from_argb_u8(a, r, g, b),
    })
}

struct Kept {
    /// When it was used last, in uses.
    used: u64,
    bytes: usize,
    shown: Option<Shown>,
}

/// The pictures used last, up to `MOST_BYTES`.
#[derive(Default)]
pub struct Cache {
    kept: HashMap<Want, Kept>,
    uses: u64,
    bytes: usize,
}

impl Cache {
    /// Known, though perhaps as one that cannot be read.
    pub fn has(&self, want: &Want) -> bool {
        self.kept.contains_key(want)
    }

    pub fn get(&mut self, want: &Want) -> Option<Shown> {
        self.uses += 1;
        let kept = self.kept.get_mut(want)?;
        kept.used = self.uses;
        kept.shown.clone()
    }

    pub fn put(&mut self, want: Want, loaded: Option<Loaded>) {
        self.uses += 1;
        let bytes = loaded.as_ref().map_or(0, |l| l.pixels.as_bytes().len());
        let shown = loaded.map(|l| Shown {
            image: Image::from_rgba8(l.pixels),
            ground: l.ground,
        });
        self.bytes += bytes;
        if let Some(old) = self.kept.insert(
            want,
            Kept {
                used: self.uses,
                bytes,
                shown,
            },
        ) {
            self.bytes -= old.bytes;
        }
        while self.bytes > MOST_BYTES {
            let oldest = self
                .kept
                .iter()
                .filter(|(_, k)| k.bytes > 0)
                .min_by_key(|(_, k)| k.used);
            let Some(oldest) = oldest.map(|(want, _)| want.clone()) else {
                break;
            };
            self.bytes -= self.kept.remove(&oldest).map_or(0, |k| k.bytes);
        }
    }

    /// Those of a benchmark that was removed.
    pub fn forget_under(&mut self, folder: &Path) {
        self.kept.retain(|want, kept| {
            let stays = !want.path.starts_with(folder);
            if !stays {
                self.bytes -= kept.bytes;
            }
            stays
        });
    }

    /// What could not be read may be there now.
    pub fn forget_missing(&mut self) {
        self.kept.retain(|_, k| k.shown.is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_drops_what_was_used_longest_ago() {
        let want = |n: u32| Want {
            path: n.to_string().into(),
            width: 512,
            height: 512,
            padded: false,
        };
        let picture = || Loaded {
            pixels: SharedPixelBuffer::new(512, 512),
            ground: Color::default(),
        };
        let mut cache = Cache::default();
        for n in 0..300 {
            cache.put(want(n), Some(picture()));
            cache.get(&want(0));
        }
        assert!(cache.bytes <= MOST_BYTES);
        assert_eq!(cache.kept.len(), MOST_BYTES >> 20);
        assert!(cache.has(&want(0)) && cache.has(&want(299)) && !cache.has(&want(1)));
    }
}
