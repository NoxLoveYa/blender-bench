//! One model turns into a newer version of itself: what the graphics card needs for it, and how far what is when.
//!
//! Both are drawn, both in the same shape between the two. A wave runs up through what differs: where it passes, the
//! shape changes, and close behind it the new surface takes the place of the old one, sample by sample. A piece that
//! only one of them has shrinks away early or grows in late, and is solid all the time.

use std::sync::Arc;
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::util::{BufferInitDescriptor, DeviceExt};

use crate::camera::Camera;
use crate::change::{self, Change};
use crate::error::{Result, broken};
use crate::gpu::Gpu;
use crate::load::Model;
use crate::matching::{Fit, Match, Way};
use crate::scene::{Vertex, short};

/// The place of a vertex in the shape of another version, as `Mate` of the shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Mate {
    /// From its own place, by lengths in the ball of its own model.
    shift: [f32; 3],
    /// Of the surface there. The last number is 1 in a piece that has nothing like it there.
    normal: [i16; 4],
}

impl From<Way> for Mate {
    fn from(way: Way) -> Self {
        Self {
            shift: way.shift.into(),
            normal: short(way.normal, f32::from(u8::from(way.alone))),
        }
    }
}

pub struct Morph {
    /// For each vertex of the old model and of the new one.
    pub ways: [Vec<Way>; 2],
    pub mates: [wgpu::Buffer; 2],
    /// How the old model lies in the ball of the new one.
    pub fit: Fit,
    pub change: Change,
    /// Where each of the two stands on the ground in its own shape, and in that of the other. In its own ball.
    pub feet: [[Foot; 2]; 2],
    /// What it takes on the card.
    pub bytes: usize,
}

impl Morph {
    /// Takes a while, so not on the thread that draws.
    pub fn new(gpu: &Arc<Gpu>, old: &Model, new: &Model) -> Result<Self> {
        let placed = Fit {
            middle: (old.middle - new.middle) / new.radius,
            radius: old.radius / new.radius,
        };
        let shapes = (read(gpu, old)?, read(gpu, new)?);
        let ((olds, old_indices), (news, new_indices)) = &shapes;
        let Match { ways, fit } = Match::new((olds, old_indices), (news, new_indices), placed)
            .ok_or_else(|| broken("no surface"))?;
        let (mates, bytes) = upload(gpu, ways.each_ref().map(|ways| ways.iter().copied()));
        let mut morph = Self {
            change: Change::of_shape([olds, news], &ways, fit),
            feet: [Foot::both(olds, &ways[0]), Foot::both(news, &ways[1])],
            ways,
            mates,
            fit,
            bytes,
        };
        change::compare(gpu, old, new, &mut morph)?;
        gpu.check()?;
        Ok(morph)
    }

    /// How long it takes, if a change of the shape takes this time.
    pub fn time(&self, whole: Duration) -> Duration {
        if self.change.shape {
            whole
        } else {
            whole.mul_f32(0.8)
        }
    }
}

/// What of a model touches the ground, or nearly.
#[derive(Clone, Copy)]
pub struct Foot {
    pub middle: Vec3,
    pub wide: f32,
}

impl Foot {
    fn both(vertices: &[Vertex], ways: &[Way]) -> [Self; 2] {
        let heights = || vertices.iter().map(|vertex| vertex.position[2]);
        let low = heights().fold(f32::INFINITY, f32::min);
        let high = heights().fold(f32::NEG_INFINITY, f32::max);
        let most = low + (high - low) * 0.05;
        [0.0, 1.0].map(|part| {
            let (from, to) = vertices
                .iter()
                .zip(ways)
                .filter(|(vertex, _)| vertex.position[2] <= most)
                .map(|(vertex, way)| Vec3::from(vertex.position) + way.shift * part)
                .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(from, to), place| {
                    (from.min(place), to.max(place))
                });
            Self {
                middle: ((from + to) / 2.0).with_z(from.z),
                wide: (to - from).truncate().length().max(0.01),
            }
        })
    }

    pub fn within(self, lies: Fit) -> Self {
        Self {
            middle: lies.place(self.middle),
            wide: self.wide * lies.radius,
        }
    }

    pub fn towards(self, to: Self, part: f32) -> Self {
        Self {
            middle: self.middle.lerp(to.middle, part),
            wide: self.wide + (to.wide - self.wide) * part,
        }
    }
}

/// An update that comes while the version before it is still turning out of an older one: how that oldest one gets to
/// the newest shape, and the newest to the oldest.
pub struct Bridge {
    pub mates: [wgpu::Buffer; 2],
    pub bytes: usize,
}

impl Bridge {
    pub fn new(gpu: &Gpu, first: &Morph, second: &Morph) -> Result<Self> {
        let [oldest, middle_back] = &first.ways;
        let [middle_on, newest] = &second.ways;
        // First to the place in the middle version, then as the surface there goes on. `scale` is the length of the
        // ball of the middle version in the own one.
        fn joined<'a>(
            ways: &'a [Way],
            on: &'a [Way],
            scale: f32,
        ) -> impl ExactSizeIterator<Item = Way> + 'a {
            ways.iter().map(move |way| {
                let corners = way.at.map(|corner| &on[corner as usize]);
                let mix = |of: fn(&Way) -> Vec3| {
                    let [a, b, c] = corners.map(of);
                    a * way.shares.x + b * way.shares.y + c * way.shares.z
                };
                Way {
                    shift: way.shift + mix(|w| w.shift) * scale,
                    normal: mix(|w| w.normal),
                    alone: corners[0].alone,
                    ..*way
                }
            })
        }
        let (mates, bytes) = upload(
            gpu,
            [
                joined(oldest, middle_on, 1.0 / first.fit.radius),
                joined(newest, middle_back, second.fit.radius),
            ],
        );
        gpu.check()?;
        Ok(Self { mates, bytes })
    }
}

fn upload<I: Iterator<Item = Way>>(gpu: &Gpu, ways: [I; 2]) -> ([wgpu::Buffer; 2], usize) {
    let lists = ways.map(|ways| ways.map(Mate::from).collect::<Vec<_>>());
    let bytes = lists.iter().map(|mates| size_of_val(&mates[..])).sum();
    let mates = lists.map(|mates| {
        gpu.device.create_buffer_init(&BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&mates),
            usage: wgpu::BufferUsages::VERTEX,
        })
    });
    (mates, bytes)
}

/// Whether the vertices of this model are those that the mates were made for. Its file may have changed since.
pub fn fits(mates: &wgpu::Buffer, model: &Model) -> bool {
    mates.size() / size_of::<Mate>() as u64 == model.vertices.size() / size_of::<Vertex>() as u64
}

/// The vertices and indices of a model, which only the graphics card has.
fn read(gpu: &Gpu, model: &Model) -> Result<(Vec<Vertex>, Vec<u32>)> {
    fn list<T: Pod>(gpu: &Gpu, buffer: &wgpu::Buffer) -> Result<Vec<T>> {
        let copy = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: buffer.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(buffer, 0, &copy, 0, buffer.size());
        let work = gpu.queue.submit([encoder.finish()]);
        gpu.read_back(&copy, buffer.size(), work, bytemuck::pod_collect_to_vec)
    }
    Ok((list(gpu, &model.vertices)?, list(gpu, &model.indices)?))
}

/// The wave through a change at one moment. The shader does the same, with the same numbers.
#[derive(Clone, Copy)]
pub struct Wave {
    /// Of the time, from 0 to 1.
    pub part: f32,
    /// How much of the time the wave takes from the lowest to the highest place that changes.
    pub lag: f32,
    pub low: f32,
    pub height: f32,
    /// Between which parts of its own time a place gets the new surface.
    pub front: (f32, f32),
    /// How bright the edge of the new surface is.
    pub sheen: f32,
}

/// A piece that only the old model has is gone after this part of its time; one that only the new one has starts then.
const GONE: f32 = 0.6;
const GROWS: f32 = 0.3;

impl Wave {
    pub fn new(change: &Change, part: f32) -> Self {
        Self {
            part,
            lag: if change.shape { 0.35 } else { 0.7 },
            low: change.low,
            height: change.height,
            front: if change.shape {
                (0.4, 0.85)
            } else {
                (0.0, 1.0)
            },
            sheen: change.sheen,
        }
    }

    /// The part of its own time that is over for a place, from 0 at the lowest to 1 at the highest.
    fn local(&self, at: f32) -> f32 {
        ((self.part - self.lag * at) / (1.0 - self.lag)).clamp(0.0, 1.0)
    }

    /// How far the lowest and the highest place are on their way.
    pub fn first_and_last(&self) -> [f32; 2] {
        [0.0, 1.0].map(|at| ease(self.local(at)))
    }

    /// How much of the new surface the lowest place has.
    pub fn given(&self) -> f32 {
        let (from, to) = self.front;
        let part = ((self.local(0.0) - from) / (to - from)).clamp(0.0, 1.0);
        part * part * (3.0 - 2.0 * part)
    }

    /// The least and the most that anything is on its way.
    pub fn ends(&self) -> [f32; 2] {
        [
            ease(((self.local(1.0) - GROWS) / (1.0 - GROWS)).max(0.0)),
            ease((self.local(0.0) / GONE).min(1.0)),
        ]
    }

    /// Whether anything of the old model is still seen, and of the new one already.
    pub fn seen(&self) -> [bool; 2] {
        let last = self.local(1.0);
        [
            last < self.front.1.max(GONE),
            self.local(0.0) > self.front.0.min(GROWS),
        ]
    }
}

/// Starts from rest and lands softly, slower than it started.
fn ease(x: f32) -> f32 {
    let x = 1.0 - (1.0 - x.min(1.0)).powf(1.5);
    x * x * (3.0 - 2.0 * x)
}

/// Leads from the camera of one model to that of a version before it which shows it as it was shown last. So the old
/// model follows the user too, although the caller knows only the new one any more.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    zoom: f32,
    /// To the right, up and towards the camera, as `Camera::target`.
    shift: Vec3,
}

impl Lens {
    pub const SAME: Self = Self {
        zoom: 1.0,
        shift: Vec3::ZERO,
    };

    pub fn between(new: Camera, old: Camera) -> Self {
        let own = |camera: Camera| {
            let (right, up, away) = camera.axes();
            let target = Vec3::from(camera.target);
            Vec3::new(target.dot(right), target.dot(up), target.dot(away))
        };
        let zoom = old.zoom / new.zoom;
        Self {
            zoom,
            shift: own(old) - own(new) / zoom,
        }
    }

    /// This one behind another.
    pub fn after(self, first: Self) -> Self {
        Self {
            zoom: self.zoom * first.zoom,
            shift: first.shift / self.zoom + self.shift,
        }
    }

    pub fn camera(self, new: Camera) -> Camera {
        let (right, up, away) = new.axes();
        let shift = right * self.shift.x + up * self.shift.y + away * self.shift.z;
        Camera {
            zoom: new.zoom * self.zoom,
            target: (Vec3::from(new.target) / self.zoom + shift).into(),
            ..new
        }
    }
}
