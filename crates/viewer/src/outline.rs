//! How far a model reaches, whichever way it is turned: a round thing leaves the corners of its bounding box empty.

use std::path::Path;

use glam::Vec3;

use crate::error::{Error, Problem, Result, broken};
use crate::glb::Glb;
use crate::material::surfaces;
use crate::{load, scene};

/// Degrees between two tilts that are measured. Between them the way is almost straight.
const STEP: f32 = 5.0;
const TILTS: usize = 19;

/// What `Camera::filling` has to know of a model.
///
/// Up and down differ: seen from above, a wide foot reaches lower than a narrow top reaches up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    /// Of the bounding box, in the units of the file.
    pub(crate) size: Vec3,
    /// From the middle of the box up to the highest and down to the lowest point in the picture, for each tilt from 0
    /// to 90 degrees.
    reach: [(f32, f32); TILTS],
}

impl Outline {
    /// Reads the file, but none of its pictures. May take a moment, so not on the UI thread.
    pub fn read(path: &Path) -> Result<Self> {
        Self::read_until(path, &|| false)
    }

    /// As `read`, but it ends with an error soon after `stop` says that nobody wants it any more.
    pub fn read_until(path: &Path, stop: &dyn Fn() -> bool) -> Result<Self> {
        let bytes = load::read(path, stop)?;
        // What was read may be cut.
        if stop() {
            return Err(broken("cancelled"));
        }
        let read = || {
            let glb = Glb::read(&bytes)?;
            let mut surfaces = surfaces(&glb)?;
            // Without normal maps no tangents are made.
            surfaces
                .iter_mut()
                .for_each(|s| s.pictures = [const { None }; 5]);
            Ok(Self::of(&scene::points(&glb, &surfaces, stop)?))
        };
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
        caught.unwrap_or_else(|_| Err(Error::new(Problem::Broken, "it cannot be measured")))
    }

    /// Of a model of which only the size is known: the whole bounding box.
    pub fn of_box(size: [f32; 3]) -> Self {
        let half = Vec3::from(size) / 2.0;
        let across = half.x.hypot(half.y);
        Self::around(size.into(), &[(across, half.z), (across, -half.z)])
    }

    pub(crate) fn of(points: &[Vec3]) -> Self {
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for point in points {
            (low, high) = (low.min(*point), high.max(*point));
        }
        let middle = (low + high) / 2.0;
        let turned = points.iter().map(|point| {
            let from = *point - middle;
            (from.x.hypot(from.y), from.z)
        });
        Self::around(high - low, &turned.collect::<Vec<_>>())
    }

    /// Points by their way from the axis and from the middle.
    fn around(size: Vec3, points: &[(f32, f32)]) -> Self {
        let mut reach = [(0.0f32, 0.0f32); TILTS];
        for (tilt, (above, below)) in reach.iter_mut().enumerate() {
            let (sin, cos) = (tilt as f32 * STEP).to_radians().sin_cos();
            for (out, up) in points {
                *above = above.max(out * sin + up * cos);
                *below = below.max(out * sin - up * cos);
            }
        }
        Self { size, reach }
    }

    /// The width that the model takes at most at this pitch, all around, and how far it goes up and down from the
    /// middle of its box.
    pub(crate) fn extent(&self, pitch: f32) -> (f32, f32, f32) {
        let tilt = pitch.abs().min(90.0) / STEP;
        let first = (tilt as usize).min(TILTS - 2);
        let (a, b) = (self.reach[first], self.reach[first + 1]);
        let between = |a: f32, b: f32| a + (b - a) * (tilt - first as f32);
        (
            self.reach[TILTS - 1].0 * 2.0,
            between(a.0, b.0),
            between(a.1, b.1),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_thing_takes_less_than_its_box() {
        let close = |a: f32, b: f32| assert!((a - b).abs() < 2e-3, "{a} is not {b}");
        // A cone of height 2 on a ring of radius 1.
        let ring = (0..360).map(|i| {
            let (y, x) = (i as f32).to_radians().sin_cos();
            Vec3::new(x + 5.0, y, 0.0)
        });
        let cone = Outline::of(&ring.chain([Vec3::new(5.0, 0.0, 2.0)]).collect::<Vec<_>>());
        let (wide, up, down) = cone.extent(0.0);
        close(wide, 2.0);
        close(up, 1.0);
        close(down, 1.0);
        // The tip stays where it is, and the ring comes down.
        let (_, up, down) = cone.extent(45.0);
        close(up, 0.5f32.sqrt());
        close(down, 2.0 * 0.5f32.sqrt());
        let (_, up, down) = cone.extent(-90.0);
        close(up, 1.0);
        close(down, 1.0);
        let square = Outline::of_box([2.0, 2.0, 2.0]);
        close(square.extent(0.0).0, 2.0 * 2f32.sqrt());
        close(square.extent(45.0).1, 0.5f32.sqrt() + 1.0);
        close(square.extent(45.0).2, 0.5f32.sqrt() + 1.0);
    }
}
