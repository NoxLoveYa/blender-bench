//! The graphics card: its device, the light of the studio, which is made once, and what a model becomes on it.

use std::num::NonZeroU64;
use std::panic::resume_unwind;
use std::pin::pin;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::task::{Context, Poll, Waker};
use std::thread::{self, ScopedJoinHandle};
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec4};
use wgpu::util::{BufferInitDescriptor, DeviceExt};

use crate::error::{Result, graphics};
use crate::material::{Sampling, Wrap};
use crate::morph::Mate;
use crate::scene::Vertex;

/// The light that a surface mirrors: a cube of this side, rougher in each smaller level.
const GLOSS: u32 = 256;
const GLOSS_LEVELS: u32 = 7;
const MATT: u32 = 16;
const REFLECTION: u32 = 64;
const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const PICTURE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Openness and depth.
pub const CREVICE: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
const GROUND: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const GROUND_SIDE: u32 = 192;
/// Half the width of the ground that is drawn, in radii of the model.
const GROUND_HALF: f32 = 1.7;
pub const SAMPLES: u32 = 4;
/// From one block of numbers for the shader to the next.
pub const STRIDE: u64 = 512;
/// A card that says nothing for so long has hung.
const PATIENCE: Duration = Duration::from_secs(10);

/// `View` of the shader.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct View {
    pub clip: Mat4,
    pub key: [Vec4; 2],
    pub rim: [Vec4; 2],
    pub away: Vec4,
    pub turn: Vec4,
    pub size: Vec4,
    pub own: Vec4,
    pub room: Vec4,
    pub waves: [Vec4; 2],
    pub fronts: [Vec4; 2],
    pub part: Vec4,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Bake {
    face: u32,
    rough: f32,
    matt: u32,
    unused: u32,
}

/// The future of wgpu is ready at once where there is no browser.
pub fn now<T>(future: impl Future<Output = T>) -> Option<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}

pub struct Layouts {
    pub view: wgpu::BindGroupLayout,
    pub material: wgpu::BindGroupLayout,
    pub studio: wgpu::BindGroupLayout,
    pub depth: wgpu::BindGroupLayout,
    pub picture: wgpu::BindGroupLayout,
    pub ground: wgpu::BindGroupLayout,
}

/// What draws a model.
pub struct Lines {
    /// Depth alone, for shadows and crevices: solid, and with holes.
    pub depth: wgpu::RenderPipeline,
    pub cutout: wgpu::RenderPipeline,
    /// One side and both sides.
    pub solid: [wgpu::RenderPipeline; 2],
    pub holed: [wgpu::RenderPipeline; 2],
    /// The far side of a see-through surface, then its near side.
    pub blend: [wgpu::RenderPipeline; 2],
}

pub struct Pipelines {
    pub model: Lines,
    pub ground: wgpu::RenderPipeline,
    pub crevice: wgpu::RenderPipeline,
    pub smooth: wgpu::RenderPipeline,
    pub picture: wgpu::RenderPipeline,
    ground_bake: wgpu::RenderPipeline,
}

/// The light of the studio, the same for all.
pub struct Studio {
    pub gloss: wgpu::TextureView,
    pub matt: wgpu::TextureView,
    pub reflection: wgpu::TextureView,
    pub smooth: wgpu::Sampler,
    pub shadow: wgpu::Sampler,
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub layouts: Layouts,
    pub pipelines: Pipelines,
    shader: wgpu::ShaderModule,
    /// Made when they are first needed.
    morphing: OnceLock<Lines>,
    pub studio: Studio,
    /// A texture of one white texel, and one of a flat normal.
    pub white: wgpu::TextureView,
    pub flat: wgpu::TextureView,
    trouble: Arc<Mutex<Option<String>>>,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        let mut options = wgpu::InstanceDescriptor::new_without_display_handle();
        options.backends = wgpu::Backends::DX12;
        options.flags = wgpu::InstanceFlags::empty();
        // The compiler that is part of Windows.
        options.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        let instance = wgpu::Instance::new(options);
        let adapter = now(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }));
        let adapter = adapter
            .ok_or_else(|| graphics("no answer"))?
            .map_err(graphics)?;
        // Windows offers its own processor as a card. That is slower than the flat pictures are good for.
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return Err(graphics("only a software card"));
        }
        let most = adapter.limits();
        let device = now(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits {
                max_buffer_size: most.max_buffer_size.min(1 << 30),
                max_texture_dimension_2d: most.max_texture_dimension_2d,
                ..Default::default()
            },
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }));
        let (device, queue) = device
            .ok_or_else(|| graphics("no answer"))?
            .map_err(graphics)?;

        // Errors come here instead of ending the program.
        let trouble = Arc::new(Mutex::new(None));
        let note = |trouble: &Arc<Mutex<Option<String>>>, text: String| {
            let mut trouble = trouble.lock().unwrap_or_else(|e| e.into_inner());
            trouble.get_or_insert(text);
        };
        let (lost, failed) = (trouble.clone(), trouble.clone());
        device.set_device_lost_callback(move |reason, text| {
            note(&lost, format!("lost: {reason:?} {text}"));
        });
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            note(&failed, error.to_string());
        }));

        let layouts = layouts(&device);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let (pipelines, studio) = thread::scope(|scope| {
            let studio = scope.spawn(|| studio(&device, &queue, &shader));
            (pipelines(&device, &shader, &layouts), joined(studio))
        });
        let texel = |format, bytes: [u8; 4]| {
            let texture = device.create_texture_with_data(
                &queue,
                &flat_texture(1, 1, format, wgpu::TextureUsages::TEXTURE_BINDING),
                wgpu::util::TextureDataOrder::LayerMajor,
                &bytes,
            );
            texture.create_view(&Default::default())
        };
        let white = texel(wgpu::TextureFormat::Rgba8Unorm, [255; 4]);
        let flat = texel(wgpu::TextureFormat::Rgba8Unorm, [128, 128, 255, 0]);
        let gpu = Self {
            layouts,
            pipelines,
            shader,
            morphing: OnceLock::new(),
            studio,
            white,
            flat,
            device,
            queue,
            trouble,
        };
        gpu.check()?;
        Ok(gpu)
    }

    /// The first thing that went wrong with the device, if any. It is of no use after that.
    pub fn check(&self) -> Result<()> {
        let trouble = self.trouble.lock().unwrap_or_else(|e| e.into_inner());
        trouble.as_ref().map_or(Ok(()), |text| Err(graphics(text)))
    }

    /// What draws a model that turns into another.
    pub fn morphing(&self) -> &Lines {
        self.morphing
            .get_or_init(|| morphing(&self.device, &self.shader, &self.layouts))
    }

    /// Waits for `work`, which wrote into this buffer, and gives its first bytes to `take`.
    pub fn read_back<T>(
        &self,
        buffer: &wgpu::Buffer,
        size: u64,
        work: Option<wgpu::SubmissionIndex>,
        take: impl FnOnce(&[u8]) -> T,
    ) -> Result<T> {
        let (tell, told) = mpsc::channel();
        buffer
            .slice(..size)
            .map_async(wgpu::MapMode::Read, move |r| {
                let _ = tell.send(r);
            });
        self.device
            .poll(wgpu::PollType::Wait {
                // Not for what is being loaded meanwhile.
                submission_index: work,
                timeout: Some(PATIENCE),
            })
            .map_err(graphics)?;
        // Another thread that waits for the card may be the one that tells.
        told.recv_timeout(PATIENCE)
            .map_err(graphics)?
            .map_err(graphics)?;
        self.check()?;
        let taken = {
            let bytes = buffer.slice(..size).get_mapped_range().map_err(graphics)?;
            take(&bytes)
        };
        buffer.unmap();
        Ok(taken)
    }

    pub fn sampler(&self, sampling: Sampling) -> wgpu::Sampler {
        let wrap = |wrap| match wrap {
            Wrap::Repeat => wgpu::AddressMode::Repeat,
            Wrap::Clamp => wgpu::AddressMode::ClampToEdge,
            Wrap::Mirror => wgpu::AddressMode::MirrorRepeat,
        };
        self.device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wrap(sampling.wrap[0]),
            address_mode_v: wrap(sampling.wrap[1]),
            mag_filter: if sampling.nearest {
                wgpu::FilterMode::Nearest
            } else {
                wgpu::FilterMode::Linear
            },
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            // The card takes only soft texels together with it.
            anisotropy_clamp: if sampling.nearest { 1 } else { 16 },
            ..Default::default()
        })
    }

    pub fn views(&self, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layouts.view,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size: NonZeroU64::new(size_of::<View>() as u64),
                }),
            }],
        })
    }

    pub fn group(
        &self,
        layout: &wgpu::BindGroupLayout,
        resources: &[wgpu::BindingResource],
    ) -> wgpu::BindGroup {
        group(&self.device, layout, resources)
    }

    /// The shadow of a model on the ground it stands on, at its lowest point, seen from all around.
    /// `draw` draws the model's depth.
    pub fn ground(&self, low: f32, draw: impl Fn(&mut wgpu::RenderPass)) -> Ground {
        let side = GROUND_SIDE;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let texture = |format| {
            let texture = self
                .device
                .create_texture(&flat_texture(side, side, format, usage));
            texture.create_view(&Default::default())
        };
        let (depth, shadow) = (texture(DEPTH), texture(GROUND));
        // Seen from below, so that the depth is the height over the ground.
        let across = 1.0 / GROUND_HALF;
        let view = View {
            clip: Mat4::from_cols(
                Vec4::X * across,
                Vec4::NEG_Y * across,
                Vec4::Z / 2.04,
                Vec4::new(0.0, 0.0, (0.01 - low) / 2.04, 1.0),
            ),
            size: Vec4::new(side as f32, side as f32, 0.0, GROUND_HALF),
            ..Default::default()
        };
        let buffer = self.device.create_buffer_init(&BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&view),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let views = self.views(&buffer);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = depth_pass(&mut encoder, &depth);
            pass.set_bind_group(0, &views, &[0]);
            draw(&mut pass);
        }
        let from = self.group(
            &self.layouts.depth,
            &[wgpu::BindingResource::TextureView(&depth)],
        );
        {
            let mut pass = screen_pass(&mut encoder, &shadow);
            pass.set_pipeline(&self.pipelines.ground_bake);
            pass.set_bind_group(0, &views, &[0]);
            pass.set_bind_group(1, &from, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        Ground {
            group: self.group(
                &self.layouts.ground,
                &[
                    wgpu::BindingResource::TextureView(&shadow),
                    wgpu::BindingResource::Sampler(&self.studio.smooth),
                ],
            ),
            height: low,
            half: GROUND_HALF,
        }
    }
}

pub struct Ground {
    pub group: wgpu::BindGroup,
    pub height: f32,
    pub half: f32,
}

pub fn flat_texture(
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    }
}

/// A pass that draws depth alone.
pub fn depth_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        depth_stencil_attachment: Some(clear_depth(view, wgpu::StoreOp::Store)),
        ..Default::default()
    })
}

pub fn clear_depth(
    view: &wgpu::TextureView,
    store: wgpu::StoreOp,
) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(1.0),
            store,
        }),
        stencil_ops: None,
    }
}

/// A pass that fills all of a texture.
pub fn screen_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: &[wgpu::BindingResource],
) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .zip(0..)
        .map(|(resource, binding)| wgpu::BindGroupEntry {
            binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

fn layouts(device: &wgpu::Device) -> Layouts {
    use wgpu::{BindingType, SamplerBindingType, TextureSampleType, TextureViewDimension};
    let layout = |types: &[BindingType]| {
        let entries: Vec<_> = types
            .iter()
            .zip(0..)
            .map(|(&ty, binding)| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty,
                count: None,
            })
            .collect();
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &entries,
        })
    };
    let numbers = |moves| BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: moves,
        min_binding_size: None,
    };
    let texture = |sample_type, view_dimension| BindingType::Texture {
        sample_type,
        view_dimension,
        multisampled: false,
    };
    let soft = TextureSampleType::Float { filterable: true };
    let hard = TextureSampleType::Float { filterable: false };
    let (flat, cube) = (TextureViewDimension::D2, TextureViewDimension::Cube);
    let sampler = BindingType::Sampler(SamplerBindingType::Filtering);
    let map = texture(soft, flat);
    Layouts {
        view: layout(&[numbers(true)]),
        material: layout(&[
            numbers(false),
            map,
            map,
            map,
            map,
            map,
            sampler,
            sampler,
            sampler,
            sampler,
            sampler,
        ]),
        studio: layout(&[
            texture(soft, cube),
            texture(soft, cube),
            map,
            sampler,
            texture(TextureSampleType::Depth, TextureViewDimension::D2Array),
            BindingType::Sampler(SamplerBindingType::Comparison),
            texture(hard, flat),
        ]),
        depth: layout(&[texture(TextureSampleType::Depth, flat)]),
        picture: layout(&[texture(hard, flat)]),
        ground: layout(&[map, sampler]),
    }
}

/// What differs between the pipelines.
struct Plan<'a> {
    groups: &'a [Option<&'a wgpu::BindGroupLayout>],
    vertex: &'a str,
    fragment: Option<(&'a str, wgpu::TextureFormat, Option<wgpu::BlendState>)>,
    cull: Option<wgpu::Face>,
    /// Whether it writes depth; without depth: none.
    depth: Option<bool>,
    samples: u32,
    /// Its alpha says how many samples of a pixel it covers.
    covers: bool,
    strip: bool,
}

impl Default for Plan<'_> {
    fn default() -> Self {
        Self {
            groups: &[],
            vertex: "vs_screen",
            fragment: None,
            cull: None,
            depth: None,
            samples: 1,
            covers: false,
            strip: false,
        }
    }
}

fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    plan: Plan,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        bind_group_layouts: plan.groups,
        ..Default::default()
    });
    let vertex = Some(wgpu::VertexBufferLayout {
        array_stride: size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Snorm16x4, 2 => Snorm16x4, 3 => Float32x4, 4 => Unorm16x4
        ],
    });
    let [near, far] = [
        wgpu::vertex_attr_array![5 => Float32x3, 6 => Snorm16x4],
        wgpu::vertex_attr_array![7 => Float32x3, 8 => Snorm16x4],
    ];
    let mates = [&near, &far].map(|attributes| {
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Mate>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes,
        })
    });
    let [near, far] = mates;
    let vertices = [vertex, near, far];
    let buffers = match plan.vertex {
        "vs_model" | "vs_depth" => 1,
        "vs_morph" | "vs_morph_depth" => 3,
        _ => 0,
    };
    let targets: Vec<_> = plan
        .fragment
        .iter()
        .filter(|(_, format, _)| *format != DEPTH)
        .map(|&(_, format, blend)| {
            Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })
        })
        .collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(plan.vertex),
            compilation_options: Default::default(),
            buffers: &vertices[..buffers],
        },
        primitive: wgpu::PrimitiveState {
            topology: if plan.strip {
                wgpu::PrimitiveTopology::TriangleStrip
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            cull_mode: plan.cull,
            ..Default::default()
        },
        depth_stencil: plan.depth.map(|write| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(write),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: plan.samples,
            alpha_to_coverage_enabled: plan.covers,
            ..Default::default()
        },
        fragment: plan.fragment.map(|(name, ..)| wgpu::FragmentState {
            module: shader,
            entry_point: Some(name),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// What a thread made; its panic goes on in this one.
fn joined<T>(thread: ScopedJoinHandle<T>) -> T {
    thread.join().unwrap_or_else(|panic| resume_unwind(panic))
}

fn pipelines(device: &wgpu::Device, shader: &wgpu::ShaderModule, layouts: &Layouts) -> Pipelines {
    let (view, material) = (Some(&layouts.view), Some(&layouts.material));
    let model = [view, material, Some(&layouts.studio)];
    let make = |plan: Plan| pipeline(device, shader, plan);
    let shaded = |fragment, covers, cull| {
        make(Plan {
            groups: &model,
            vertex: "vs_model",
            fragment: Some((fragment, PICTURE, None)),
            cull,
            depth: Some(true),
            samples: SAMPLES,
            covers,
            ..Default::default()
        })
    };
    let over = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
    let blend = |cull| {
        make(Plan {
            groups: &model,
            vertex: "vs_model",
            fragment: Some(("fs_blend", PICTURE, Some(over))),
            cull: Some(cull),
            depth: Some(false),
            samples: SAMPLES,
            ..Default::default()
        })
    };
    let screen = |group: &wgpu::BindGroupLayout, fragment, format| {
        make(Plan {
            groups: &[view, Some(group)],
            fragment: Some((fragment, format, None)),
            ..Default::default()
        })
    };
    let back = Some(wgpu::Face::Back);
    // Windows takes most of the time until the first picture to compile these three, so they are made at once.
    let (solid, holed, blend) = thread::scope(|scope| {
        let solid = scope.spawn(|| [back, None].map(|cull| shaded("fs_solid_plain", false, cull)));
        let holed = scope.spawn(|| [back, None].map(|cull| shaded("fs_solid", true, cull)));
        let blend = [wgpu::Face::Front, wgpu::Face::Back].map(blend);
        (joined(solid), joined(holed), blend)
    });
    let lines = Lines {
        depth: make(Plan {
            groups: &[view],
            vertex: "vs_depth",
            depth: Some(true),
            ..Default::default()
        }),
        cutout: make(Plan {
            groups: &[view, material],
            vertex: "vs_model",
            fragment: Some(("fs_cutout", DEPTH, None)),
            depth: Some(true),
            ..Default::default()
        }),
        solid,
        holed,
        blend,
    };
    Pipelines {
        model: lines,
        ground: make(Plan {
            groups: &[view, Some(&layouts.ground)],
            vertex: "vs_ground",
            fragment: Some(("fs_ground", PICTURE, Some(over))),
            depth: Some(false),
            samples: SAMPLES,
            strip: true,
            ..Default::default()
        }),
        crevice: screen(&layouts.depth, "fs_crevice", CREVICE),
        smooth: screen(&layouts.picture, "fs_smooth", CREVICE),
        picture: screen(&layouts.picture, "fs_picture", PICTURE),
        ground_bake: screen(&layouts.depth, "fs_ground_bake", GROUND),
    }
}

fn morphing(device: &wgpu::Device, shader: &wgpu::ShaderModule, layouts: &Layouts) -> Lines {
    let (view, material) = (Some(&layouts.view), Some(&layouts.material));
    let model = [view, material, Some(&layouts.studio)];
    let make = |plan: Plan| pipeline(device, shader, plan);
    let shaded = |fragment, blend, cull| {
        make(Plan {
            groups: &model,
            vertex: "vs_morph",
            fragment: Some((fragment, PICTURE, blend)),
            cull,
            depth: Some(blend.is_none()),
            samples: SAMPLES,
            ..Default::default()
        })
    };
    let back = [Some(wgpu::Face::Back), None];
    let (solid, blend) = thread::scope(|scope| {
        let solid = scope.spawn(|| back.map(|cull| shaded("fs_morph", None, cull)));
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let blend = [wgpu::Face::Front, wgpu::Face::Back]
            .map(|cull| shaded("fs_morph_blend", over, Some(cull)));
        (joined(solid), blend)
    });
    Lines {
        depth: make(Plan {
            groups: &[view],
            vertex: "vs_morph_depth",
            depth: Some(true),
            ..Default::default()
        }),
        cutout: make(Plan {
            groups: &[view, material],
            vertex: "vs_morph",
            fragment: Some(("fs_morph_cutout", DEPTH, None)),
            depth: Some(true),
            ..Default::default()
        }),
        holed: solid.clone(),
        solid,
        blend,
    }
}

/// Makes the light of `studio` in the shader ready for each roughness.
fn studio(device: &wgpu::Device, queue: &wgpu::Queue, shader: &wgpu::ShaderModule) -> Studio {
    let numbers = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let make = |fragment, format, groups: &[_]| {
        pipeline(
            device,
            shader,
            Plan {
                groups,
                fragment: Some((fragment, format, None)),
                ..Default::default()
            },
        )
    };
    let light = make("fs_light", LIGHT, &[None, Some(&numbers)]);
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let cube = |side, levels: u32, matt| {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 6,
            },
            mip_level_count: levels,
            ..flat_texture(side, side, LIGHT, usage)
        });
        for level in 0..levels {
            // One at a time, so that a slow card is never busy for long.
            let mut encoder = device.create_command_encoder(&Default::default());
            for face in 0..6 {
                let view = texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    base_array_layer: face,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                let bake = Bake {
                    face,
                    rough: level as f32 / (levels.max(2) - 1) as f32,
                    matt,
                    unused: 0,
                };
                let buffer = device.create_buffer_init(&BufferInitDescriptor {
                    label: None,
                    contents: bytemuck::bytes_of(&bake),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let group = group(device, &numbers, &[buffer.as_entire_binding()]);
                let mut pass = screen_pass(&mut encoder, &view);
                pass.set_pipeline(&light);
                pass.set_bind_group(1, &group, &[]);
                pass.draw(0..3, 0..1);
            }
            queue.submit([encoder.finish()]);
        }
        texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        })
    };
    let reflection = device
        .create_texture(&flat_texture(
            REFLECTION,
            REFLECTION,
            wgpu::TextureFormat::Rg16Float,
            usage,
        ))
        .create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = screen_pass(&mut encoder, &reflection);
        pass.set_pipeline(&make("fs_reflection", wgpu::TextureFormat::Rg16Float, &[]));
        pass.draw(0..3, 0..1);
    }
    queue.submit([encoder.finish()]);
    let smooth = wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    };
    Studio {
        gloss: cube(GLOSS, GLOSS_LEVELS, 0),
        matt: cube(MATT, 1, 1),
        reflection,
        shadow: device.create_sampler(&wgpu::SamplerDescriptor {
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..smooth.clone()
        }),
        smooth: device.create_sampler(&smooth),
    }
}
