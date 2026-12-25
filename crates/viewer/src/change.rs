//! What changed between two versions of a model, as it is seen: their bytes, names and vertices say nothing about that.

use std::sync::Arc;

use crate::camera::Camera;
use crate::draw::{Ask, Renderer, Turning, framed};
use crate::error::Result;
use crate::gpu::Gpu;
use crate::load::Model;
use crate::matching::{Fit, Way};
use crate::morph::Morph;
use crate::scene::Vertex;

/// The surfaces are compared in pictures of this side, from all sides, from above and from below.
const SIDE: u32 = 384;
const ANGLES: [(f32, f32); 6] = [
    (0.0, 0.0),
    (90.0, 0.0),
    (180.0, 0.0),
    (270.0, 0.0),
    (45.0, 60.0),
    (225.0, -60.0),
];
/// Squares of so many pixels are compared by their mean, in which the noise of a new encoding is gone.
const SQUARE: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Change {
    pub shape: bool,
    /// Textures, colours or anything else that is seen on a shape that stays or is carried along.
    pub surface: bool,
    /// Where it is: the lowest place, and from there to the highest, in the ball of the new model.
    pub low: f32,
    pub height: f32,
    /// How bright the edge of the new surface may be: hardly for a small correction.
    pub sheen: f32,
}

impl Change {
    /// Of the shape alone.
    pub fn of_shape(models: [&[Vertex]; 2], ways: &[Vec<Way>; 2], fit: Fit) -> Self {
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        for ((vertices, ways), lies) in models.into_iter().zip(ways).zip([fit, Fit::SAME]) {
            for (vertex, way) in vertices.iter().zip(ways) {
                if way.is_still() {
                    continue;
                }
                let from = vertex.position[2];
                let middle = lies.middle.z + (from + way.shift.z / 2.0) * lies.radius;
                (low, high) = (low.min(middle), high.max(middle));
            }
        }
        Self {
            shape: low <= high,
            surface: false,
            low,
            height: high - low,
            sheen: 0.0,
        }
    }

    pub fn is_seen(&self) -> bool {
        self.shape || self.surface
    }
}

/// Draws the old model in the shape of the new one beside the new one, and notes where they differ.
pub fn compare(gpu: &Arc<Gpu>, old: &Model, new: &Model, morph: &mut Morph) -> Result<()> {
    let mut renderer = Renderer::new(gpu.clone());
    let pixels = SIDE as f32 / framed(new, &[]);
    let (mut squares, mut others, mut far, mut worst) = (0, 0, 0.0, 0.0f32);
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    // Where the shape changed, the old surface does not lie exactly on the new one.
    let least = if morph.change.shape { 14.0 } else { 2.5 };
    for (yaw, pitch) in ANGLES {
        let camera = Camera::at(yaw, pitch);
        let ask = |only| Ask {
            model: old,
            camera,
            width: SIDE,
            height: SIDE,
            pitches: &[],
            turns: vec![Turning {
                to: new,
                camera,
                morph,
                bridge: None,
                part: 1.0,
            }],
            only: Some(only),
        };
        let pictures = renderer.draw(&[ask(0), ask(1)])?;
        let (a, b) = (&pictures[0], &pictures[1]);
        let ground = &a[..3];
        let side = SIDE as usize;
        for row in (0..side).step_by(SQUARE) {
            for column in (0..side).step_by(SQUARE) {
                let (mut sums, mut covered) = ([0i32; 3], false);
                for y in row..row + SQUARE {
                    let line = (y * side + column) * 4..(y * side + column + SQUARE) * 4;
                    for (a, b) in a[line.clone()].chunks(4).zip(b[line].chunks(4)) {
                        covered |= a[..3] != *ground || b[..3] != *ground;
                        for (sum, (a, b)) in sums.iter_mut().zip(a.iter().zip(b)) {
                            *sum += i32::from(*a) - i32::from(*b);
                        }
                    }
                }
                if !covered {
                    continue;
                }
                let most = sums.iter().map(|sum| sum.abs()).max().unwrap_or(0);
                let apart = most as f32 / (SQUARE * SQUARE) as f32;
                squares += 1;
                far += apart;
                worst = worst.max(apart);
                if apart < least {
                    continue;
                }
                others += 1;
                let (top, bottom) = if pitch == 0.0 {
                    let height = |row: usize| (side as f32 / 2.0 - row as f32) / pixels;
                    (height(row), height(row + SQUARE))
                } else {
                    let half = new.size.z / new.radius / 2.0;
                    (half, -half)
                };
                (low, high) = (low.min(bottom), high.max(top));
            }
        }
    }
    let change = &mut morph.change;
    change.surface = if change.shape {
        others * 12 > squares
    } else {
        // A new encoding of a picture may be off by more in a square or two.
        others * 100 > squares || worst > 8.0
    };
    if change.surface {
        change.sheen = (far / squares.max(1) as f32 / 30.0).clamp(0.0, 1.0);
        if change.shape {
            low = low.min(change.low);
            high = high.max(change.low + change.height);
        }
        (change.low, change.height) = (low, high - low);
    }
    change.height = change.height.max(0.02);
    Ok(())
}
