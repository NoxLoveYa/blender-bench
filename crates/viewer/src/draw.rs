//! Draws models into pictures, many with one set of textures to draw on.

use std::mem;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use glam::{Mat4, Vec3, Vec4};

use crate::camera::{Camera, direction, framing};
use crate::error::{Result, graphics};
use crate::gpu::{
    CREVICE, DEPTH, Gpu, PICTURE, SAMPLES, STRIDE, View, clear_depth, depth_pass, flat_texture,
    screen_pass,
};
use crate::load::{self, Material, Model};
use crate::material::Mode;
use crate::scene::Part;

const SHADOW_SIDE: u32 = 2048;
/// The lamps that cast shadows: degrees around the model from the camera, and above the horizon.
const KEY: (f32, f32) = (-35.0, 40.0);
const RIM: (f32, f32) = (150.0, 35.0);
/// The grey of the flat pictures.
const GROUND: f64 = 0.2;
const GROUND_SHADOW: f32 = 0.62;
/// Up to this size a picture is drawn with twice the pixels each way and scaled down, for finer edges and gloss.
const FINE: u32 = 1_600_000;
/// A card that says nothing for so long has hung.
const PATIENCE: Duration = Duration::from_secs(10);
/// Rows of a texture come from the card at multiples of this.
const ROW: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;

/// One picture to draw.
pub struct Ask<'a> {
    pub model: &'a Model,
    pub camera: Camera,
    pub width: u32,
    pub height: u32,
    pub pitches: &'a [f32],
}

impl Ask<'_> {
    fn scale(&self) -> u32 {
        if self.width * self.height <= FINE {
            2
        } else {
            1
        }
    }

    fn row(&self) -> u32 {
        (self.width * 4).next_multiple_of(ROW)
    }
}

/// What a picture is drawn on, as large as the largest needs.
struct Canvas {
    /// The picture, and the scene before it is scaled down.
    picture: (u32, u32),
    scene: (u32, u32),
    samples: wgpu::TextureView,
    sample_depth: wgpu::TextureView,
    resolved: wgpu::TextureView,
    resolved_group: wgpu::BindGroup,
    depth: wgpu::TextureView,
    depth_group: wgpu::BindGroup,
    rough: wgpu::TextureView,
    rough_group: wgpu::BindGroup,
    crevices: wgpu::TextureView,
    studio: wgpu::BindGroup,
    out: wgpu::Texture,
}

pub struct Renderer {
    gpu: Arc<Gpu>,
    /// One layer for each lamp, and both together.
    shadows: [wgpu::TextureView; 2],
    both_shadows: wgpu::TextureView,
    canvas: Option<Canvas>,
    numbers: wgpu::Buffer,
    numbers_group: wgpu::BindGroup,
    back: Option<wgpu::Buffer>,
}

impl Renderer {
    pub fn new(gpu: Arc<Gpu>) -> Self {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let shadows = gpu.device.create_texture(&wgpu::TextureDescriptor {
            size: wgpu::Extent3d {
                width: SHADOW_SIDE,
                height: SHADOW_SIDE,
                depth_or_array_layers: 2,
            },
            ..flat_texture(SHADOW_SIDE, SHADOW_SIDE, DEPTH, usage)
        });
        let layer = |layer| {
            shadows.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        let numbers = numbers(&gpu, 3);
        Self {
            shadows: [layer(0), layer(1)],
            both_shadows: shadows.create_view(&Default::default()),
            canvas: None,
            numbers_group: gpu.views(&numbers),
            numbers,
            back: None,
            gpu,
        }
    }

    /// The pictures, RGBA with a full alpha, in the order they were asked for.
    pub fn draw(&mut self, asks: &[Ask]) -> Result<Vec<Vec<u8>>> {
        if asks.is_empty() {
            return Ok(Vec::new());
        }
        self.prepare(asks);
        let gpu = self.gpu.clone();
        let canvas = self.canvas.as_ref().ok_or_else(|| graphics("no canvas"))?;
        let size: u64 = asks
            .iter()
            .map(|ask| u64::from(ask.row() * ask.height))
            .sum();
        let back = match self.back.take() {
            // One that is much too large is let go.
            Some(back) if (size..=size * 4).contains(&back.size()) => back,
            _ => gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mut offset = 0;
        for (ask, first) in asks.iter().zip((0..).step_by(3)) {
            self.encode(&mut encoder, canvas, ask, first);
            encoder.copy_texture_to_buffer(
                canvas.out.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &back,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset,
                        bytes_per_row: Some(ask.row()),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: ask.width,
                    height: ask.height,
                    depth_or_array_layers: 1,
                },
            );
            offset += u64::from(ask.row() * ask.height);
        }
        let mine = gpu.queue.submit([encoder.finish()]);
        gpu.check()?;

        let (tell, told) = mpsc::channel();
        back.slice(..size).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tell.send(r);
        });
        gpu.device
            .poll(wgpu::PollType::Wait {
                // Not for what is being loaded meanwhile.
                submission_index: mine,
                timeout: Some(PATIENCE),
            })
            .map_err(graphics)?;
        told.try_recv().map_err(graphics)?.map_err(graphics)?;
        gpu.check()?;
        let mut pictures = Vec::with_capacity(asks.len());
        {
            let bytes = back.slice(..size).get_mapped_range().map_err(graphics)?;
            let mut rest = &bytes[..];
            for ask in asks {
                let row = ask.row() as usize;
                let (mine, after) = rest.split_at(row * ask.height as usize);
                rest = after;
                let width = ask.width as usize * 4;
                let mut picture = Vec::with_capacity(width * ask.height as usize);
                for line in mine.chunks_exact(row) {
                    picture.extend_from_slice(&line[..width]);
                }
                pictures.push(picture);
            }
        }
        back.unmap();
        self.back = Some(back);
        Ok(pictures)
    }

    /// Lets go of what only drawing needs.
    pub fn rest(&mut self) {
        (self.canvas, self.back) = (None, None);
    }

    /// Makes room for these pictures and writes their numbers.
    fn prepare(&mut self, asks: &[Ask]) {
        let round = |side: u32| side.next_multiple_of(64);
        let most = |side: &dyn Fn(&Ask) -> u32| round(asks.iter().map(side).max().unwrap_or(1));
        let picture = (most(&|ask| ask.width), most(&|ask| ask.height));
        let scene = (
            most(&|ask| ask.width * ask.scale()),
            most(&|ask| ask.height * ask.scale()),
        );
        if self
            .canvas
            .as_ref()
            .is_none_or(|c| (c.picture, c.scene) != (picture, scene))
        {
            // The old one first, so that the two are not there together.
            self.canvas = None;
            self.canvas = Some(self.canvas(picture, scene));
        }

        let mut bytes = Vec::with_capacity(asks.len() * 3 * STRIDE as usize);
        for view in asks.iter().flat_map(views) {
            bytes.extend_from_slice(bytemuck::bytes_of(&view));
            bytes.resize(bytes.len().next_multiple_of(STRIDE as usize), 0);
        }
        if self.numbers.size() < bytes.len() as u64 {
            self.numbers = numbers(&self.gpu, asks.len() as u64 * 3);
            self.numbers_group = self.gpu.views(&self.numbers);
        }
        self.gpu.queue.write_buffer(&self.numbers, 0, &bytes);
    }

    fn canvas(&self, picture: (u32, u32), scene: (u32, u32)) -> Canvas {
        let gpu = &self.gpu;
        let draw = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let read = draw | wgpu::TextureUsages::TEXTURE_BINDING;
        let texture = |(width, height), format, usage, sample_count| {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                sample_count,
                ..flat_texture(width, height, format, usage)
            });
            texture.create_view(&Default::default())
        };
        let group = |layout, view: &wgpu::TextureView| {
            gpu.group(layout, &[wgpu::BindingResource::TextureView(view)])
        };
        let resolved = texture(scene, PICTURE, read, 1);
        let depth = texture(picture, DEPTH, read, 1);
        let rough = texture(picture, CREVICE, read, 1);
        let crevices = texture(picture, CREVICE, read, 1);
        let light = &gpu.studio;
        Canvas {
            picture,
            scene,
            samples: texture(scene, PICTURE, draw, SAMPLES),
            sample_depth: texture(scene, DEPTH, draw, SAMPLES),
            resolved_group: group(&gpu.layouts.picture, &resolved),
            resolved,
            depth_group: group(&gpu.layouts.depth, &depth),
            depth,
            rough_group: group(&gpu.layouts.picture, &rough),
            rough,
            studio: gpu.group(
                &gpu.layouts.studio,
                &[
                    wgpu::BindingResource::TextureView(&light.gloss),
                    wgpu::BindingResource::TextureView(&light.matt),
                    wgpu::BindingResource::TextureView(&light.reflection),
                    wgpu::BindingResource::Sampler(&light.smooth),
                    wgpu::BindingResource::TextureView(&self.both_shadows),
                    wgpu::BindingResource::Sampler(&light.shadow),
                    wgpu::BindingResource::TextureView(&crevices),
                ],
            ),
            crevices,
            out: gpu.device.create_texture(&flat_texture(
                picture.0,
                picture.1,
                PICTURE,
                draw | wgpu::TextureUsages::COPY_SRC,
            )),
        }
    }

    fn encode(&self, encoder: &mut wgpu::CommandEncoder, canvas: &Canvas, ask: &Ask, first: u64) {
        let gpu = &self.gpu;
        let model = ask.model;
        let numbers = |pass: &mut wgpu::RenderPass, index: u64| {
            pass.set_bind_group(0, &self.numbers_group, &[(index * STRIDE) as u32]);
        };
        let (width, height) = (ask.width as f32, ask.height as f32);
        let picture = |pass: &mut wgpu::RenderPass| {
            pass.set_viewport(0.0, 0.0, width, height, 0.0, 1.0);
        };
        let depth = |pass: &mut wgpu::RenderPass| {
            load::depth(
                gpu,
                pass,
                &model.vertices,
                &model.indices,
                &model.parts,
                &model.materials,
            );
        };
        for (shadow, index) in self.shadows.iter().zip(1..) {
            let mut pass = depth_pass(encoder, shadow);
            numbers(&mut pass, first + index);
            depth(&mut pass);
        }
        {
            let mut pass = depth_pass(encoder, &canvas.depth);
            picture(&mut pass);
            numbers(&mut pass, first);
            depth(&mut pass);
        }
        let filter = |encoder: &mut _, to, pipeline, from: &wgpu::BindGroup| {
            let mut pass = screen_pass(encoder, to);
            picture(&mut pass);
            pass.set_pipeline(pipeline);
            numbers(&mut pass, first);
            pass.set_bind_group(1, from, &[]);
            pass.draw(0..3, 0..1);
        };
        filter(
            encoder,
            &canvas.rough,
            &gpu.pipelines.crevice,
            &canvas.depth_group,
        );
        filter(
            encoder,
            &canvas.crevices,
            &gpu.pipelines.smooth,
            &canvas.rough_group,
        );
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &canvas.samples,
                    depth_slice: None,
                    resolve_target: Some(&canvas.resolved),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: GROUND,
                            g: GROUND,
                            b: GROUND,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(clear_depth(
                    &canvas.sample_depth,
                    wgpu::StoreOp::Discard,
                )),
                ..Default::default()
            });
            let scale = ask.scale() as f32;
            pass.set_viewport(0.0, 0.0, width * scale, height * scale, 0.0, 1.0);
            numbers(&mut pass, first);
            pass.set_bind_group(2, &canvas.studio, &[]);
            self.scene(&mut pass, ask);
        }
        filter(
            encoder,
            &canvas.out.create_view(&Default::default()),
            &gpu.pipelines.picture,
            &canvas.resolved_group,
        );
    }

    fn scene(&self, pass: &mut wgpu::RenderPass, ask: &Ask) {
        let lines = &self.gpu.pipelines;
        let model = ask.model;
        // Under everything, as the camera is above it whenever it is seen.
        if ask.camera.pitch > 0.0 {
            pass.set_pipeline(&lines.ground);
            pass.set_bind_group(1, &model.ground.group, &[]);
            pass.draw(0..4, 0..1);
        }
        pass.set_vertex_buffer(0, model.vertices.slice(..));
        pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint32);
        let draw = |pass: &mut wgpu::RenderPass, line, part: &Part, material: &Material| {
            pass.set_pipeline(line);
            pass.set_bind_group(1, &material.group, &[]);
            pass.draw_indexed(part.indices.clone(), 0, 0..1);
        };
        let parts = || {
            let materials = &model.materials;
            model.parts.iter().map(|p| (p, &materials[p.material]))
        };
        for (part, material) in parts().filter(|(_, m)| m.has_solid) {
            let both = usize::from(material.double_sided);
            let line = if material.mode == Mode::Opaque {
                &lines.solid[both]
            } else {
                &lines.holed[both]
            };
            draw(pass, line, part, material);
        }
        let away = ask.camera.axes().2;
        let mut clear: Vec<_> = parts().filter(|(_, m)| m.mode == Mode::Blend).collect();
        clear.sort_by(|(a, _), (b, _)| a.middle.dot(away).total_cmp(&b.middle.dot(away)));
        for (part, material) in clear {
            if material.double_sided {
                draw(pass, &lines.blend[0], part, material);
            }
            draw(pass, &lines.blend[1], part, material);
        }
    }
}

fn numbers(gpu: &Gpu, count: u64) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: count * STRIDE,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The numbers of a picture for the shader: of its camera, then of each lamp.
fn views(ask: &Ask) -> [View; 3] {
    const _: () = assert!(mem::size_of::<View>() <= STRIDE as usize);
    let (model, camera) = (ask.model, ask.camera);
    let width = framing(model.size, ask.pitches) / model.radius;
    // Pixels for a length of 1.
    let scale = camera.pixels((ask.width, ask.height)) / width;
    let (right, up, away) = camera.axes();
    let target = Vec3::from(camera.target) * width;
    let row = |axis: Vec3, side: u32| {
        let axis = axis * (2.0 * scale / side as f32);
        axis.extend(-axis.dot(target))
    };
    let depth = |to: Vec3| (to * -0.49).extend(0.5);
    let matrix = |x: Vec4, y: Vec4, z: Vec4| Mat4::from_cols(x, y, z, Vec4::W).transpose();
    let lamp = |(around, above): (f32, f32)| {
        let yaw = camera.yaw + around;
        let right = Camera::at(yaw, 0.0).axes().0;
        let to = direction(yaw, above);
        (right, to.cross(right), to)
    };
    let (key, rim) = (lamp(KEY), lamp(RIM));
    // The ground is seen from above only, and comes in slowly.
    let ground = (camera.pitch / 6.0).clamp(0.0, 1.0) * GROUND_SHADOW;
    let view = View {
        clip: matrix(row(right, ask.width), row(up, ask.height), depth(away)),
        key: [key.0.extend(0.0), key.1.extend(0.0)],
        rim: [rim.0.extend(0.0), rim.1.extend(0.0)],
        away: away.extend(ground),
        turn: Vec4::new(
            camera.yaw.to_radians().cos(),
            camera.yaw.to_radians().sin(),
            ask.scale() as f32,
            model.ground.height,
        ),
        size: Vec4::new(
            ask.width as f32,
            ask.height as f32,
            scale,
            model.ground.half,
        ),
    };
    let shadow = |(right, up, to): (Vec3, Vec3, Vec3)| View {
        clip: matrix(
            (right * 0.98).extend(0.0),
            (up * 0.98).extend(0.0),
            depth(to),
        ),
        ..view
    };
    [view, shadow(key), shadow(rim)]
}
