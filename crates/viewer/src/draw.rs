//! Draws models into pictures, many with one set of textures to draw on.

use std::mem;
use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};

use crate::camera::{Camera, direction, framing};
use crate::error::{Result, graphics};
use crate::gpu::{
    CREVICE, DEPTH, Gpu, Lines, PICTURE, SAMPLES, STRIDE, View, clear_depth, depth_pass,
    flat_texture, screen_pass,
};
use crate::load::{self, Material, Model};
use crate::matching::Fit;
use crate::material::Mode;
use crate::morph::{Bridge, Morph, Wave};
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
/// Rows of a texture come from the card at multiples of this.
const ROW: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;

/// One picture to draw.
pub struct Ask<'a> {
    pub model: &'a Model,
    pub camera: Camera,
    pub width: u32,
    pub height: u32,
    pub pitches: &'a [f32],
    /// The model is on its way to a newer version, and maybe that one to the next already.
    pub turns: Vec<Turning<'a>>,
    /// Draws only this one of the versions, all of it.
    pub only: Option<usize>,
}

pub struct Turning<'a> {
    pub to: &'a Model,
    /// As `Ask::camera`, for the newer version.
    pub camera: Camera,
    pub morph: &'a Morph,
    /// Over the turn before this one, if there is one.
    pub bridge: Option<&'a Bridge>,
    /// Of the time, from 0 to 1.
    pub part: f32,
}

/// What stands in a picture: a model, and its places in the other versions while it turns into the newest.
struct Actor<'a> {
    model: &'a Model,
    mates: Option<[&'a wgpu::Buffer; 2]>,
    /// Its shape is another one there, so that a triangle may turn around on its way.
    turns: bool,
    /// Where its numbers are.
    first: u64,
}

impl<'a> Ask<'a> {
    /// All that is to be seen just now.
    fn actors(&self) -> Vec<Actor<'a>> {
        let mates = match &self.turns[..] {
            [] => vec![None],
            [turn] => turn.morph.mates.iter().map(|m| Some([m, m])).collect(),
            [one, two, ..] => {
                let far = two.bridge.map_or(&two.morph.mates, |bridge| &bridge.mates);
                let ([a, b], [c, d]) = (&one.morph.mates, &two.morph.mates);
                vec![Some([a, &far[0]]), Some([b, c]), Some([d, &far[1]])]
            }
        };
        let seen = |index: usize| {
            if let Some(only) = self.only {
                return only == index;
            }
            // The one before it has begun to give way to it, and it is not all gone for the next.
            let turn = |turn: &Turning| Wave::new(&turn.morph.change, turn.part).seen();
            (index == 0 || turn(&self.turns[index - 1])[1])
                && self.turns[index..].iter().all(|next| turn(next)[0])
        };
        let turns = self.turns.iter().any(|turn| turn.morph.change.shape);
        self.versions()
            .zip(mates)
            .enumerate()
            .filter(|(index, _)| seen(*index))
            .map(|(index, (model, mates))| Actor {
                model,
                mates,
                turns,
                first: index as u64 * 3,
            })
            .collect()
    }

    fn versions(&self) -> impl Iterator<Item = &'a Model> {
        [self.model]
            .into_iter()
            .chain(self.turns.iter().map(|turn| turn.to))
    }

    fn scale(&self) -> u32 {
        // Not one version alone, which is only compared: the means of its squares are no better for finer edges.
        if self.only.is_none() && self.width * self.height <= FINE {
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
        let mut first = 0;
        for ask in asks {
            let actors = ask.actors();
            for (index, actor) in actors.iter().enumerate() {
                let last = index == actors.len() - 1;
                self.encode(&mut encoder, canvas, ask, actor, first, (index == 0, last));
            }
            first += 3 * (1 + ask.turns.len() as u64);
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
        let pictures = gpu.read_back(&back, size, mine, |bytes| {
            let mut pictures = Vec::with_capacity(asks.len());
            let mut rest = bytes;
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
            pictures
        })?;
        self.back = Some(back);
        Ok(pictures)
    }

    /// What it holds on the card now.
    pub fn bytes(&self) -> usize {
        let shadows = 2 * (SHADOW_SIDE * SHADOW_SIDE * 4) as usize;
        let canvas = self.canvas.as_ref().map_or(0, |canvas| {
            let pixels = |(width, height): (u32, u32)| width as usize * height as usize;
            // Colour and depth of each sample and the picture they become; then depth, twice the crevices and `out`.
            pixels(canvas.scene) * (SAMPLES as usize * 8 + 4) + pixels(canvas.picture) * 24
        });
        let back = self.back.as_ref().map_or(0, wgpu::Buffer::size);
        shadows + canvas + (back + self.numbers.size()) as usize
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
        for view in asks.iter().flat_map(shots).flat_map(|shot| views(&shot)) {
            bytes.extend_from_slice(bytemuck::bytes_of(&view));
            bytes.resize(bytes.len().next_multiple_of(STRIDE as usize), 0);
        }
        if self.numbers.size() < bytes.len() as u64 {
            self.numbers = numbers(&self.gpu, bytes.len() as u64 / STRIDE);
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

    /// Draws a model into the picture. `ends` says whether it is the first and the last there, and `asked` where the
    /// numbers of the picture are.
    fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &Canvas,
        ask: &Ask,
        actor: &Actor,
        asked: u64,
        ends: (bool, bool),
    ) {
        let gpu = &self.gpu;
        let (model, first) = (actor.model, asked + actor.first);
        let lines = if actor.mates.is_some() {
            gpu.morphing()
        } else {
            &gpu.pipelines.model
        };
        let numbers = |pass: &mut wgpu::RenderPass, index: u64| {
            pass.set_bind_group(0, &self.numbers_group, &[(index * STRIDE) as u32]);
        };
        let (width, height) = (ask.width as f32, ask.height as f32);
        let picture = |pass: &mut wgpu::RenderPass| {
            pass.set_viewport(0.0, 0.0, width, height, 0.0, 1.0);
        };
        let depth = |pass: &mut wgpu::RenderPass| {
            set(pass, actor.mates);
            load::depth(
                lines,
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
            let (begins, is_last) = ends;
            let store = if is_last {
                wgpu::StoreOp::Discard
            } else {
                wgpu::StoreOp::Store
            };
            let mut samples = wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: GROUND,
                    g: GROUND,
                    b: GROUND,
                    a: 1.0,
                }),
                store,
            };
            let mut sample_depth = clear_depth(&canvas.sample_depth, store);
            if !begins {
                samples.load = wgpu::LoadOp::Load;
                sample_depth.depth_ops = Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store,
                });
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &canvas.samples,
                    depth_slice: None,
                    resolve_target: is_last.then_some(&canvas.resolved),
                    ops: samples,
                })],
                depth_stencil_attachment: Some(sample_depth),
                ..Default::default()
            });
            let scale = ask.scale() as f32;
            pass.set_viewport(0.0, 0.0, width * scale, height * scale, 0.0, 1.0);
            // Under everything, as the camera is above it whenever it is seen.
            if begins && ask.camera.pitch > 0.0 {
                pass.set_pipeline(&gpu.pipelines.ground);
                for (version, index) in ask.versions().zip(0..) {
                    numbers(&mut pass, asked + index * 3);
                    pass.set_bind_group(1, &version.ground.group, &[]);
                    pass.draw(0..4, 0..1);
                }
            }
            numbers(&mut pass, first);
            pass.set_bind_group(2, &canvas.studio, &[]);
            self.scene(&mut pass, ask, actor, lines);
        }
        if !ends.1 {
            return;
        }
        filter(
            encoder,
            &canvas.out.create_view(&Default::default()),
            &gpu.pipelines.picture,
            &canvas.resolved_group,
        );
    }

    fn scene(&self, pass: &mut wgpu::RenderPass, ask: &Ask, actor: &Actor, lines: &Lines) {
        let model = actor.model;
        pass.set_vertex_buffer(0, model.vertices.slice(..));
        set(pass, actor.mates);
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
            let both = usize::from(material.double_sided || actor.turns);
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

fn set(pass: &mut wgpu::RenderPass, mates: Option<[&wgpu::Buffer; 2]>) {
    for (mates, slot) in mates.into_iter().flatten().zip(1..) {
        pass.set_vertex_buffer(slot, mates.slice(..));
    }
}

/// One model in a picture, by lengths in the ball that is drawn.
struct Shot<'a> {
    ask: &'a Ask<'a>,
    /// Pixels for a length of 1.
    scale: f32,
    target: Vec3,
    ground: Ground,
    /// What only the shader needs.
    more: View,
}

/// The shadow under a model: its middle, half the width of its picture, and how much of it is seen.
struct Ground {
    middle: Vec3,
    half: f32,
    seen: f32,
}

/// The width of the picture at zoom 1, by lengths in the ball of the model.
pub fn framed(model: &Model, pitches: &[f32]) -> f32 {
    framing(model.size, pitches) / model.radius
}

/// What the camera sees of a model, by lengths in the ball of the newest one.
#[derive(Clone, Copy)]
struct Frame {
    /// Across the shorter side of the picture.
    across: f32,
    target: Vec3,
}

impl Frame {
    fn new(model: &Model, camera: Camera, pitches: &[f32], lies: Fit) -> Self {
        let width = framed(model, pitches);
        Self {
            across: width / camera.zoom * lies.radius,
            target: lies.place(Vec3::from(camera.target) * width),
        }
    }

    /// Each edge of the picture that moves outwards does so with the first that moves, and one that moves inwards with the
    /// last, so that nothing is cut off on its way.
    fn on_the_way(self, to: Self, wave: Wave, camera: Camera) -> Self {
        let mix = |a: f32, b: f32, part: f32| a + (b - a) * part;
        let [first, last] = wave.first_and_last();
        let (right, up, away) = camera.axes();
        let sides = [right, up].map(|axis| {
            let edge = |side: f32| {
                let [from, to] = [self, to].map(|f| f.target.dot(axis) * side + f.across / 2.0);
                mix(from, to, if to > from { first } else { last })
            };
            let (low, high) = (edge(-1.0), edge(1.0));
            (axis * (high - low) / 2.0, high + low)
        });
        let depth = mix(self.target.dot(away), to.target.dot(away), first);
        Self {
            across: sides[0].1.max(sides[1].1),
            target: sides[0].0 + sides[1].0 + away * depth,
        }
    }
}

fn shots<'a>(ask: &'a Ask<'a>) -> Vec<Shot<'a>> {
    let size = (ask.width, ask.height);
    let model = ask.model;
    if ask.turns.is_empty() {
        let width = framed(model, ask.pitches);
        return vec![Shot {
            ask,
            scale: ask.camera.pixels(size) / width,
            target: Vec3::from(ask.camera.target) * width,
            ground: Ground {
                middle: Vec3::Z * model.ground.height,
                half: model.ground.half,
                seen: 1.0,
            },
            more: View::default(),
        }];
    }
    // How each version lies in the ball of the newest one.
    let mut lies = vec![Fit::SAME];
    for turn in ask.turns.iter().rev() {
        lies.push(turn.morph.fit.within(lies[lies.len() - 1]));
    }
    lies.reverse();

    let mut frame = Frame::new(model, ask.camera, ask.pitches, lies[0]);
    let mut feet = vec![ask.turns[0].morph.feet[0][0]];
    let mut stands = feet[0].within(lies[0]);
    // The balls that hold every place on its way: some are ahead of others.
    let mut balls = vec![lies[0]];
    let mut shades = vec![1.0];
    let mut more = View::default();
    for (index, (turn, &lie)) in ask.turns.iter().zip(&lies[1..]).enumerate() {
        let change = &turn.morph.change;
        // The wave was measured in the ball of the version that it leads to.
        let mut wave = Wave::new(change, turn.part);
        (wave.low, wave.height) = (
            lie.middle.z + wave.low * lie.radius,
            wave.height * lie.radius,
        );
        let next = Frame::new(turn.to, turn.camera, ask.pitches, lie);
        frame = frame.on_the_way(next, wave, ask.camera);
        balls = wave
            .ends()
            .iter()
            .flat_map(|&part| balls.iter().map(move |ball| ball.towards(lie, part)))
            .collect();
        // The shadow stays under the base that is seen: under the old one, until the new surface is there.
        let [first, _] = wave.first_and_last();
        let given = wave.given();
        let [[_, old_there], [new, new_there]] = turn.morph.feet;
        let old = stands.towards(old_there.within(lies[index]), first);
        stands = old.towards(new_there.towards(new, first).within(lie), given);
        feet.push(new);
        shades.iter_mut().for_each(|s| *s *= 1.0 - given);
        shades.push(given);
        more.waves[index] = Vec4::new(wave.part, wave.lag, wave.low, wave.height);
        more.fronts[index] = Vec4::new(wave.front.0, wave.front.1, wave.sheen, 0.0);
    }
    if ask.turns.len() == 1 {
        more.waves[1] = Vec4::W;
        more.fronts[1] = Vec4::Y;
    }
    let ball = balls.into_iter().reduce(Fit::around).unwrap_or(Fit::SAME);
    more.room = ball.middle.extend(ball.radius);
    lies.iter()
        .zip(shades)
        .zip(ask.versions().zip(feet))
        .enumerate()
        .map(|(index, ((lies, seen), (model, foot)))| Shot {
            ask,
            scale: size.0.min(size.1) as f32 / frame.across * ball.radius,
            target: (frame.target - ball.middle) / ball.radius,
            // All shadows lie under the same foot, so that one can take the place of the other.
            ground: {
                let scale = stands.wide / foot.wide / ball.radius;
                let middle = (stands.middle - ball.middle) / ball.radius;
                Ground {
                    middle: middle - foot.middle.with_z(0.0) * scale,
                    half: model.ground.half * scale,
                    seen,
                }
            },
            more: View {
                own: lies.middle.extend(lies.radius),
                part: Vec4::new(
                    index as f32,
                    f32::from(u8::from(ask.only.is_some())),
                    0.0,
                    0.0,
                ),
                ..more
            },
        })
        .collect()
}

/// The numbers of a model in a picture for the shader: of its camera, then of each lamp.
fn views(shot: &Shot) -> [View; 3] {
    const _: () = assert!(mem::size_of::<View>() <= STRIDE as usize);
    let (ask, camera, scale) = (shot.ask, shot.ask.camera, shot.scale);
    let (right, up, away) = camera.axes();
    let row = |axis: Vec3, side: u32| {
        let axis = axis * (2.0 * scale / side as f32);
        axis.extend(-axis.dot(shot.target))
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
    let ground = (camera.pitch / 6.0).clamp(0.0, 1.0) * GROUND_SHADOW * shot.ground.seen;
    let view = View {
        clip: matrix(row(right, ask.width), row(up, ask.height), depth(away)),
        key: [key.0.extend(0.0), key.1.extend(0.0)],
        rim: [rim.0.extend(0.0), rim.1.extend(0.0)],
        away: away.extend(ground),
        turn: Vec4::new(
            camera.yaw.to_radians().cos(),
            camera.yaw.to_radians().sin(),
            ask.scale() as f32,
            shot.ground.middle.z,
        ),
        size: Vec4::new(ask.width as f32, ask.height as f32, scale, shot.ground.half),
        part: shot
            .more
            .part
            .with_z(shot.ground.middle.x)
            .with_w(shot.ground.middle.y),
        ..shot.more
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
