//! Pictures out of the file, as smaller and smaller levels for the graphics card.

use std::io::Cursor;
use std::sync::{LazyLock, Mutex};

use glam::Vec3;
use image::{ImageError, ImageFormat, ImageReader};

use crate::error::{Error, Problem, Result, broken, too_large};
use crate::material::Slot;

/// Of one picture: 8192 x 8192.
const MOST_PIXELS: u64 = 1 << 26;
/// Over 4096 x 4096 a picture is large: in full size it takes up to hundreds of MB that nothing counts, so of all
/// loaders only one at a time holds such a one.
const LARGE_PIXELS: u64 = 1 << 24;
static UNPACKING: Mutex<()> = Mutex::new(());

/// What the shader reads from a texture, which is less than the picture holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    /// sRGB with alpha.
    Color,
    /// A direction in RGB, and in alpha how much the directions that became this texel differ: a smaller level is
    /// rougher instead of smoother.
    Normal,
    /// Roughness and metal.
    Rough,
    Occlusion,
}

impl From<Slot> for Kind {
    fn from(slot: Slot) -> Self {
        match slot {
            Slot::Base | Slot::Emissive => Self::Color,
            Slot::Normal => Self::Normal,
            Slot::Rough => Self::Rough,
            Slot::Occlusion => Self::Occlusion,
        }
    }
}

impl Kind {
    pub fn bytes(self) -> usize {
        match self {
            Self::Color | Self::Normal => 4,
            Self::Rough => 2,
            Self::Occlusion => 1,
        }
    }

    pub fn format(self) -> wgpu::TextureFormat {
        match self {
            Self::Color => wgpu::TextureFormat::Rgba8UnormSrgb,
            Self::Normal => wgpu::TextureFormat::Rgba8Unorm,
            Self::Rough => wgpu::TextureFormat::Rg8Unorm,
            Self::Occlusion => wgpu::TextureFormat::R8Unorm,
        }
    }
}

pub struct Level {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

fn reader(bytes: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>> {
    let format = match bytes {
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [0xFF, 0xD8, ..] => ImageFormat::Jpeg,
        [b'R', b'I', b'F', b'F', ..] => ImageFormat::WebP,
        _ => {
            return Err(Error::new(
                Problem::Unsupported,
                "a picture of another kind",
            ));
        }
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1 << 14);
    limits.max_image_height = Some(1 << 14);
    // 16 bits for each of four channels.
    limits.max_alloc = Some(MOST_PIXELS * 8);
    reader.limits(limits);
    Ok(reader)
}

fn fault(error: ImageError) -> Error {
    match error {
        ImageError::Limits(_) => too_large(error),
        _ => broken(error),
    }
}

/// The size of a picture, from its head alone.
pub fn dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    let (width, height) = reader(bytes)?.into_dimensions().map_err(fault)?;
    if u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(too_large("a picture in it"));
    }
    Ok((width, height))
}

/// How often a picture of this size is halved until neither side is over `cap`.
pub fn halvings((width, height): (u32, u32), cap: u32) -> u32 {
    let mut count = 0;
    while width.max(height) >> count > cap {
        count += 1;
    }
    count
}

/// The memory that all levels take.
pub fn cost((width, height): (u32, u32), cap: u32, kind: Kind) -> usize {
    let halved = halvings((width, height), cap);
    let side = |side: u32| (side >> halved).max(1) as usize;
    side(width) * side(height) * kind.bytes() * 4 / 3
}

/// The levels from the largest that fits into `cap` down to one texel. A large picture first waits for its turn, and is
/// not unpacked if `stop` says by then that nobody wants it any more.
pub fn levels(bytes: &[u8], kind: Kind, cap: u32, stop: &dyn Fn() -> bool) -> Result<Vec<Level>> {
    let size = dimensions(bytes)?;
    let large = u64::from(size.0) * u64::from(size.1) > LARGE_PIXELS;
    let _one = large.then(|| UNPACKING.lock().unwrap_or_else(|e| e.into_inner()));
    if stop() {
        return Err(broken("cancelled"));
    }
    let picture = reader(bytes)?.decode().map_err(fault)?.into_rgba8();
    let (width, height) = picture.dimensions();
    let mut level = Level {
        width,
        height,
        bytes: pick(picture.into_raw(), kind),
    };
    let mut skip = halvings(size, cap);
    let mut levels = Vec::new();
    loop {
        let last = level.width == 1 && level.height == 1;
        let smaller = (!last).then(|| halved(&level, kind));
        if skip == 0 {
            levels.push(level);
        } else {
            skip -= 1;
        }
        match smaller {
            Some(smaller) => level = smaller,
            None => return Ok(levels),
        }
    }
}

/// The channels that the shader reads.
fn pick(mut rgba: Vec<u8>, kind: Kind) -> Vec<u8> {
    match kind {
        Kind::Color => rgba,
        Kind::Normal => {
            for texel in rgba.as_chunks_mut::<4>().0 {
                texel[3] = 0;
            }
            rgba
        }
        Kind::Rough => rgba
            .as_chunks()
            .0
            .iter()
            .flat_map(|&[_, g, b, _]| [g, b])
            .collect(),
        Kind::Occlusion => rgba.as_chunks().0.iter().map(|&[r, _, _, _]| r).collect(),
    }
}

/// Each texel is the mean of four.
fn halved(from: &Level, kind: Kind) -> Level {
    let (width, height) = ((from.width / 2).max(1), (from.height / 2).max(1));
    let texel = kind.bytes();
    let row = from.width as usize * texel;
    // A side of one texel stays: its only texel counts twice.
    let next = |side: u32, step: usize| if side > 1 { step } else { 0 };
    let (right, down) = (next(from.width, texel), next(from.height, row));
    let mut bytes = Vec::with_capacity(width as usize * height as usize * texel);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let at = y * 2 * row + x * 2 * texel;
            let four = [at, at + right, at + down, at + right + down]
                .map(|at| &from.bytes[at..at + texel]);
            match kind {
                Kind::Color => bytes.extend(mean_color(four)),
                Kind::Normal => bytes.extend(mean_normal(four)),
                Kind::Rough | Kind::Occlusion => bytes.extend((0..texel).map(|c| {
                    let sum: u32 = four.iter().map(|t| u32::from(t[c])).sum();
                    ((sum + 2) / 4) as u8
                })),
            }
        }
    }
    Level {
        width,
        height,
        bytes,
    }
}

/// Of sRGB: the light of each, in 1/65535.
static LIGHT: LazyLock<[u32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|value| {
        let value = value as f32 / 255.0;
        let light = if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        };
        (light * 65535.0).round() as u32
    })
});

/// The other way, for each sixteenth.
static SRGB: LazyLock<Vec<u8>> = LazyLock::new(|| {
    (0..=4096)
        .map(|light| {
            let light = light as f32 / 4096.0;
            let value = if light <= 0.003_130_8 {
                light * 12.92
            } else {
                1.055 * light.powf(1.0 / 2.4) - 0.055
            };
            (value * 255.0).round() as u8
        })
        .collect()
});

/// The mean of the light. A texel counts as much as it is seen, so that what is hidden does not show at an edge.
fn mean_color(four: [&[u8]; 4]) -> [u8; 4] {
    let alpha: u32 = four.iter().map(|t| u32::from(t[3])).sum();
    let mean = |channel: usize| {
        let light = |weight: fn(u32) -> u32| -> u32 {
            four.iter()
                .map(|t| LIGHT[t[channel] as usize] * weight(t[3].into()))
                .sum()
        };
        let light = light(|alpha| alpha)
            .checked_div(alpha)
            .unwrap_or_else(|| light(|_| 1) / 4);
        SRGB[(light as usize + 8) >> 4]
    };
    [mean(0), mean(1), mean(2), ((alpha + 2) / 4) as u8]
}

fn mean_normal(four: [&[u8]; 4]) -> [u8; 4] {
    let sum: Vec3 = four
        .iter()
        .map(|t| {
            let direction = Vec3::new(t[0].into(), t[1].into(), t[2].into()) / 127.5 - 1.0;
            let spread = f32::from(t[3]) / 255.0;
            direction.normalize_or(Vec3::Z) * (1.0 - spread * spread)
        })
        .sum();
    let length = (sum.length() / 4.0).min(1.0);
    let [x, y, z] = (sum.normalize_or(Vec3::Z) * 127.5 + 127.5).to_array();
    let spread = (1.0 - length).sqrt() * 255.0;
    [x, y, z, spread].map(|v| v.round() as u8)
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    use super::*;

    #[test]
    fn a_large_picture_that_nobody_wants_when_its_turn_comes_is_not_unpacked() {
        let mut png = Cursor::new(Vec::new());
        image::GrayImage::new(4097, 4096)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        let unpack = |stop: &dyn Fn() -> bool| levels(&png, Kind::Occlusion, 16, stop);
        // Whatever ends it while it has its turn, the next one gets one.
        assert!(catch_unwind(AssertUnwindSafe(|| unpack(&|| panic!("on purpose")))).is_err());

        let cancelled = AtomicBool::new(false);
        let turn = UNPACKING.lock().unwrap_or_else(|e| e.into_inner());
        thread::scope(|scope| {
            let waits = scope.spawn(|| unpack(&|| cancelled.load(Ordering::SeqCst)).is_err());
            cancelled.store(true, Ordering::SeqCst);
            drop(turn);
            assert!(waits.join().unwrap());
        });
        assert!(unpack(&|| false).is_ok());
    }
}
