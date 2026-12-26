//! From a file to a model on the graphics card, off the thread that draws.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use glam::Vec3;
use wgpu::util::{BufferInitDescriptor, DeviceExt};

use crate::error::{Error, Problem, Result, broken, too_large};
use crate::glb::Glb;
use crate::gpu::{self, Gpu, Ground, Lines};
use crate::material::{Mode, SLOTS, Slot, Surface, surfaces};
use crate::scene::{self, Part, Scene, Vertex};
use crate::texture::{self, Kind};

const MOST_BYTES: u64 = 1 << 30;
/// What all pictures of a file may have together: 64 of 4096 x 4096. A small file can hold more, and take minutes.
const MOST_PIXELS: u64 = 1 << 30;
/// Textures are not made smaller than this to fit.
const LEAST_CAP: u32 = 128;

pub struct Material {
    pub group: wgpu::BindGroup,
    pub mode: Mode,
    pub double_sided: bool,
    /// Not all of it is see-through.
    pub has_solid: bool,
}

pub struct Model {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub parts: Vec<Part>,
    pub materials: Vec<Material>,
    pub ground: Ground,
    /// Of the bounding box, in the units of the file.
    pub middle: Vec3,
    pub size: Vec3,
    /// How many of these units are 1 in `vertices`.
    pub radius: f32,
    /// What it takes on the card.
    pub bytes: usize,
    /// The longest side that a texture could have, and whether one was made smaller for it.
    pub cap: u32,
    pub reduced: bool,
}

/// How much of a model is wanted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The longest side of a texture.
    pub cap: u32,
    /// The bytes it may take on the card. Its textures are made smaller until it fits.
    pub share: usize,
}

/// `stop` says whether nobody wants it any more; what is returned then is of no use. `planned` is told how many bytes
/// it takes on the card before any of them is put there.
///
/// A texture that cannot be used is left out, and all of them when they do not fit: only the geometry can fail it.
pub fn load(
    gpu: &Gpu,
    bytes: &[u8],
    limits: Limits,
    stop: &dyn Fn() -> bool,
    planned: &dyn Fn(usize),
) -> Result<Model> {
    let glb = Glb::read(bytes)?;
    let surfaces = surfaces(&glb)?;
    let scene = scene::build(&glb, &surfaces, stop)?;
    let (plans, cap) = plan(&glb, &surfaces, &scene, limits)?;
    planned(mesh_bytes(&scene) + texture_bytes(&plans, cap));

    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let model = upload(gpu, &glb, surfaces, scene, plans, cap, stop);
    if let Some(Some(error)) = gpu::now(scope.pop()) {
        return Err(too_large(error));
    }
    gpu.check()?;
    model
}

/// All of the file at once. It is open only meanwhile, and others may write, rename or delete it.
pub fn read(path: &Path, stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    let unreadable = |error| Error::new(Problem::Unreadable, error);
    let mut file = File::open(path).map_err(unreadable)?.take(MOST_BYTES + 1);
    let mut bytes = Vec::new();
    while !stop() {
        if (&mut file)
            .take(8 << 20)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?
            == 0
        {
            break;
        }
    }
    if bytes.len() as u64 > MOST_BYTES {
        return Err(too_large("the file"));
    }
    Ok(bytes)
}

pub type Plans = HashMap<(usize, Kind), (u32, u32)>;

/// The textures to make with their sizes, and the longest side they may have.
pub fn plan(
    glb: &Glb,
    surfaces: &[Surface],
    scene: &Scene,
    limits: Limits,
) -> Result<(Plans, u32)> {
    let mut plans = Plans::new();
    let mut pixels = 0;
    // Each picture is read once for each kind, also one that fails. Many may name the same bytes.
    let mut seen = HashSet::new();
    let mut unread = MOST_BYTES;
    for (slot, picture) in surfaces
        .iter()
        .flat_map(|s| SLOTS.into_iter().zip(&s.pictures))
    {
        let Some(picture) = picture else {
            continue;
        };
        let key = (picture.image, Kind::from(slot));
        if !seen.insert(key) {
            continue;
        }
        let Ok(bytes) = glb.image(picture.image) else {
            continue;
        };
        let Some(left) = unread.checked_sub(bytes.len() as u64) else {
            continue;
        };
        unread = left;
        let Ok((width, height)) = texture::dimensions(bytes) else {
            continue;
        };
        let with_it = pixels + u64::from(width) * u64::from(height);
        if with_it <= MOST_PIXELS {
            pixels = with_it;
            plans.insert(key, (width, height));
        }
    }
    let mesh = mesh_bytes(scene);
    if limits.share < mesh {
        return Err(too_large("its share of the memory"));
    }
    let mut cap = limits.cap.next_power_of_two();
    while limits.share < mesh + texture_bytes(&plans, cap) {
        if cap <= LEAST_CAP {
            plans.clear();
            break;
        }
        cap /= 2;
    }
    Ok((plans, cap))
}

fn mesh_bytes(scene: &Scene) -> usize {
    size_of_val(&scene.vertices[..]) + size_of_val(&scene.indices[..])
}

fn texture_bytes(plans: &Plans, cap: u32) -> usize {
    plans
        .iter()
        .map(|((_, kind), size)| texture::cost(*size, cap, *kind))
        .sum()
}

fn upload(
    gpu: &Gpu,
    glb: &Glb,
    mut surfaces: Vec<Surface>,
    scene: Scene,
    plans: Plans,
    cap: u32,
    stop: &dyn Fn() -> bool,
) -> Result<Model> {
    let bytes = mesh_bytes(&scene) + texture_bytes(&plans, cap);
    let buffer = |contents: &[u8], usage| {
        gpu.device.create_buffer_init(&BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let vertices = buffer(
        bytemuck::cast_slice(&scene.vertices),
        wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
    );
    let indices = buffer(
        bytemuck::cast_slice(&scene.indices),
        wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_SRC,
    );
    let low = lowest(&scene.vertices);
    let (middle, size, radius) = (scene.middle, scene.size, scene.radius);
    let parts = scene.parts;
    drop((scene.vertices, scene.indices));

    // Smaller than they are, or left out for lack of room: more of it may make the model better.
    let has_pictures = surfaces
        .iter()
        .any(|s| s.pictures.iter().any(Option::is_some));
    let reduced = plans.values().any(|size| texture::halvings(*size, cap) > 0)
        || plans.is_empty() && has_pictures && cap <= LEAST_CAP;
    let mut textures = HashMap::new();
    for &(image, kind) in plans.keys() {
        if stop() {
            return Err(broken("cancelled"));
        }
        // One that is damaged further on than its head is left out.
        let levels = glb
            .image(image)
            .and_then(|bytes| texture::levels(bytes, kind, cap, stop));
        if let Ok(levels) = levels {
            textures.insert((image, kind), texture(gpu, &levels, kind));
        }
    }
    for surface in &mut surfaces {
        for slot in SLOTS {
            let picture = surface.pictures[slot as usize].as_ref();
            if picture.is_some_and(|p| !textures.contains_key(&(p.image, Kind::from(slot)))) {
                surface.leave_out(slot);
            }
        }
    }

    let mut samplers = HashMap::new();
    let materials = surfaces
        .iter()
        .map(|surface| {
            for picture in surface.pictures.iter().flatten() {
                samplers
                    .entry(picture.sampling)
                    .or_insert_with(|| gpu.sampler(picture.sampling));
            }
            let numbers = buffer(
                bytemuck::bytes_of(&surface.numbers),
                wgpu::BufferUsages::UNIFORM,
            );
            let mut resources = vec![numbers.as_entire_binding()];
            resources.extend(SLOTS.iter().zip(&surface.pictures).map(|(&slot, picture)| {
                let plain = if slot == Slot::Normal {
                    &gpu.flat
                } else {
                    &gpu.white
                };
                let texture = picture
                    .as_ref()
                    .map_or(plain, |p| &textures[&(p.image, Kind::from(slot))]);
                wgpu::BindingResource::TextureView(texture)
            }));
            resources.extend(surface.pictures.iter().map(|picture| {
                let sampler = picture
                    .as_ref()
                    .map_or(&gpu.studio.smooth, |p| &samplers[&p.sampling]);
                wgpu::BindingResource::Sampler(sampler)
            }));
            Material {
                group: gpu.group(&gpu.layouts.material, &resources),
                mode: surface.mode,
                double_sided: surface.double_sided,
                has_solid: surface.has_solid(),
            }
        })
        .collect::<Vec<_>>();

    let ground = gpu.ground(low, |pass| {
        let lines = &gpu.pipelines.model;
        depth(lines, pass, &vertices, &indices, &parts, &materials);
    });
    Ok(Model {
        vertices,
        indices,
        parts,
        materials,
        ground,
        middle,
        size,
        radius,
        bytes,
        cap,
        reduced,
    })
}

/// Draws the depth of all that is solid.
pub fn depth(
    lines: &Lines,
    pass: &mut wgpu::RenderPass,
    vertices: &wgpu::Buffer,
    indices: &wgpu::Buffer,
    parts: &[Part],
    materials: &[Material],
) {
    pass.set_vertex_buffer(0, vertices.slice(..));
    pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
    for part in parts {
        let material = &materials[part.material];
        if !material.has_solid {
            continue;
        }
        if material.mode == Mode::Opaque {
            pass.set_pipeline(&lines.depth);
        } else {
            pass.set_pipeline(&lines.cutout);
            pass.set_bind_group(1, &material.group, &[]);
        }
        pass.draw_indexed(part.indices.clone(), 0, 0..1);
    }
}

fn texture(gpu: &Gpu, levels: &[texture::Level], kind: Kind) -> wgpu::TextureView {
    let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        mip_level_count: levels.len() as u32,
        ..gpu::flat_texture(levels[0].width, levels[0].height, kind.format(), usage)
    });
    for (level, mip_level) in levels.iter().zip(0..) {
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                mip_level,
                ..texture.as_image_copy()
            },
            &level.bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(level.width * kind.bytes() as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: level.width,
                height: level.height,
                depth_or_array_layers: 1,
            },
        );
    }
    // Now, so that the copies of a whole model do not wait in memory together.
    gpu.queue.submit([]);
    texture.create_view(&Default::default())
}

fn lowest(vertices: &[Vertex]) -> f32 {
    vertices
        .iter()
        .map(|vertex| vertex.position[2])
        .fold(f32::INFINITY, f32::min)
}
