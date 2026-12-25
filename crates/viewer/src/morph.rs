//! One model turns into a newer version of itself: what the graphics card needs for it, and how far what is when.
//!
//! Both are drawn, both in the same shape between the two. In the middle one gives way to the other, sample by sample.
//! A piece that only one of them has shrinks away early or grows in late, and is solid all the time.

use bytemuck::Pod;
use glam::Vec3;
use wgpu::util::{BufferInitDescriptor, DeviceExt};

use crate::camera::Camera;
use crate::error::{Result, broken};
use crate::gpu::Gpu;
use crate::load::Model;
use crate::matching::{self, Fit, Mate};
use crate::scene::Vertex;

pub struct Morph {
    /// For each vertex of the old model and of the new one: its place in the shape of the other.
    pub mates: [wgpu::Buffer; 2],
    /// How the old model lies in the ball of the new one.
    pub fit: Fit,
    /// What it takes on the card.
    pub bytes: usize,
}

impl Morph {
    /// Takes a while, so not on the thread that draws.
    pub fn new(gpu: &Gpu, old: &Model, new: &Model) -> Result<Self> {
        let placed = Fit {
            middle: (old.middle - new.middle) / new.radius,
            radius: old.radius / new.radius,
        };
        let (old, new) = (read(gpu, old)?, read(gpu, new)?);
        let (mates, fit) = matching::mates((&old.0, &old.1), (&new.0, &new.1), placed)
            .ok_or_else(|| broken("no surface"))?;
        let bytes = mates.iter().map(|m| size_of_val(&m[..])).sum();
        let mates = mates.map(|mates| {
            gpu.device.create_buffer_init(&BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&mates),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        // They are made now, so that the first picture need not wait for them.
        gpu.morphing();
        gpu.check()?;
        Ok(Self { mates, fit, bytes })
    }

    /// Whether it was made for these models. Their files may have changed since.
    pub fn is_of(&self, old: &Model, new: &Model) -> bool {
        self.mates.iter().zip([old, new]).all(|(mates, model)| {
            mates.size() / size_of::<Mate>() as u64
                == model.vertices.size() / size_of::<Vertex>() as u64
        })
    }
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

/// How far everything is at one moment, each from 0 to 1.
#[derive(Clone, Copy)]
pub struct Moment {
    pub shape: f32,
    /// How much of the old model gave way to the new one.
    pub given: f32,
    /// Pieces that only the old model has, and those that only the new one has.
    pub gone: f32,
    pub grown: f32,
}

impl Moment {
    /// `part` of the time is over.
    pub fn at(part: f32) -> Self {
        let within = |from: f32, to: f32| ease(((part - from) / (to - from)).clamp(0.0, 1.0));
        Self {
            shape: within(0.0, 1.0),
            given: within(0.12, 0.75),
            gone: within(0.0, 0.6),
            grown: within(0.35, 1.0),
        }
    }
}

/// Starts and ends at rest.
fn ease(x: f32) -> f32 {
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
