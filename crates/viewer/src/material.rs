//! What a material of the file means for the shader.

use bytemuck::{Pod, Zeroable};
use glam::{Affine2, Vec2};

use crate::error::{Result, broken, too_large};
use crate::glb::{self, Glb, TextureInfo, get};

/// Each takes places on the graphics card, of which there are not many.
const MOST_MATERIALS: usize = 2000;
/// Stands for a colour that only a texture knew, which is not there.
pub const LIGHT_GREY: f32 = 0.6;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Opaque,
    Mask,
    Blend,
}

/// The place of a texture in a material, in the order of the shader.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Slot {
    Base,
    Normal,
    /// Roughness and metal.
    Rough,
    Occlusion,
    Emissive,
}

pub const SLOTS: [Slot; 5] = [
    Slot::Base,
    Slot::Normal,
    Slot::Rough,
    Slot::Occlusion,
    Slot::Emissive,
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Wrap {
    #[default]
    Repeat,
    Clamp,
    Mirror,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Sampling {
    pub wrap: [Wrap; 2],
    /// Hard texels when seen from near, as for pixel art.
    pub nearest: bool,
}

/// Which texture coordinates are used, and how they are moved.
#[derive(Clone, Copy, Default)]
pub struct Map {
    pub set: usize,
    transform: Affine2,
}

impl Map {
    pub fn apply(&self, uv: Vec2) -> Vec2 {
        self.transform.transform_point2(uv)
    }
}

pub struct Picture {
    pub image: usize,
    pub sampling: Sampling,
    map: Map,
}

/// As the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Numbers {
    base: [f32; 4],
    /// The last number is the strength of the normal map.
    emissive: [f32; 4],
    /// The reflection of what is no metal, seen head on; the last number is that of its edges.
    specular: [f32; 4],
    metal: f32,
    rough: f32,
    occlusion: f32,
    cutoff: f32,
    clearcoat: f32,
    clearcoat_rough: f32,
    transmission: f32,
    mode: u32,
    unlit: u32,
    /// A bit for each slot whose texture uses the second coordinates.
    second: u32,
    unused: [u32; 2],
    /// Two rows for each slot.
    maps: [[[f32; 4]; 2]; 5],
}

pub struct Surface {
    pub mode: Mode,
    pub double_sided: bool,
    pub numbers: Numbers,
    /// In the order of `SLOTS`.
    pub pictures: [Option<Picture>; 5],
}

impl Surface {
    pub fn normal_map(&self) -> bool {
        self.pictures[Slot::Normal as usize].is_some()
    }

    pub fn normal_uv(&self) -> Map {
        self.pictures[Slot::Normal as usize]
            .as_ref()
            .map_or(Map::default(), |p| p.map)
    }

    /// Without the texture of this slot, which cannot be used. A factor that only said how much of the texture to
    /// take goes too.
    pub fn leave_out(&mut self, slot: Slot) {
        self.pictures[slot as usize] = None;
        let numbers = &mut self.numbers;
        match slot {
            Slot::Base if numbers.base[..3] == [1.0; 3] => {
                numbers.base[..3].fill(LIGHT_GREY);
            }
            // All metal is what a file says that leaves it to the texture.
            Slot::Rough if numbers.metal == 1.0 => numbers.metal = 0.0,
            // Or all of the surface would glow.
            Slot::Emissive => numbers.emissive[..3].fill(0.0),
            _ => {}
        }
    }

    /// The colour, the glow and the metal that the factors alone give.
    #[cfg(test)]
    pub fn plain(&self) -> ([f32; 4], [f32; 3], f32) {
        let [r, g, b, _] = self.numbers.emissive;
        (self.numbers.base, [r, g, b], self.numbers.metal)
    }

    /// Whether some of a see-through surface may still be solid.
    pub fn has_solid(&self) -> bool {
        self.mode != Mode::Blend
            || (self.numbers.base[3] >= 0.99 && self.numbers.transmission == 0.0)
    }
}

/// The materials of the file, and last the one of a primitive that names none.
pub fn surfaces(glb: &Glb) -> Result<Vec<Surface>> {
    if glb.json.materials.len() > MOST_MATERIALS {
        return Err(too_large("the number of materials"));
    }
    let plain = glb::Material::default();
    glb.json
        .materials
        .iter()
        .chain([&plain])
        .map(|material| surface(glb, material))
        .collect()
}

fn surface(glb: &Glb, material: &glb::Material) -> Result<Surface> {
    let (pbr, more) = (&material.pbr_metallic_roughness, &material.extensions);
    let infos = [
        &pbr.base_color_texture,
        &material.normal_texture,
        &pbr.metallic_roughness_texture,
        &material.occlusion_texture,
        &material.emissive_texture,
    ];
    let mut pictures = [const { None }; 5];
    let mut maps = [[[0.0; 4]; 2]; 5];
    let mut second = 0;
    // Those whose texture names nothing that is there.
    let mut lost = Vec::new();
    for (slot, info) in infos.into_iter().enumerate() {
        if let Some(info) = info {
            let Ok(picture) = picture(glb, info) else {
                lost.push(SLOTS[slot]);
                continue;
            };
            let (matrix, by) = (
                picture.map.transform.matrix2,
                picture.map.transform.translation,
            );
            maps[slot] = [
                [matrix.x_axis.x, matrix.y_axis.x, by.x, 0.0],
                [matrix.x_axis.y, matrix.y_axis.y, by.y, 0.0],
            ];
            second |= (picture.map.set as u32) << slot;
            pictures[slot] = Some(picture);
        }
    }
    let mode = match material.alpha_mode.as_deref() {
        Some("MASK") => Mode::Mask,
        Some("BLEND") => Mode::Blend,
        _ => Mode::Opaque,
    };
    let clearcoat = more.clearcoat.as_ref();
    let transmission = more.transmission.as_ref().map_or(0.0, |t| unit(t.factor));
    let strength = more.emissive_strength.as_ref().and_then(|e| e.strength);
    let strength = finite(strength.unwrap_or(1.0)).clamp(0.0, 1e4);
    let ior = more.ior.as_ref().and_then(|i| i.ior).unwrap_or(1.5);
    let head_on = ((ior - 1.0) / (ior + 1.0)).powi(2);
    let (edge, tint) = more.specular.as_ref().map_or((1.0, [1.0; 3]), |s| {
        (
            unit(s.specular_factor.unwrap_or(1.0)),
            s.specular_color_factor.unwrap_or([1.0; 3]),
        )
    });
    let [r, g, b] = tint.map(|t| unit(finite(t) * finite(head_on)) * edge);
    let [er, eg, eb] = material
        .emissive_factor
        .map(|e| finite(e).max(0.0) * strength);
    let scale = |info: &Option<TextureInfo>, of: fn(&TextureInfo) -> Option<f32>| {
        finite(info.as_ref().and_then(of).unwrap_or(1.0))
    };
    let numbers = Numbers {
        base: pbr.base_color_factor.unwrap_or([1.0; 4]).map(unit),
        emissive: [er, eg, eb, scale(&material.normal_texture, |i| i.scale)],
        specular: [r, g, b, edge],
        metal: unit(pbr.metallic_factor.unwrap_or(1.0)),
        rough: unit(pbr.roughness_factor.unwrap_or(1.0)),
        occlusion: unit(scale(&material.occlusion_texture, |i| i.strength)),
        cutoff: finite(material.alpha_cutoff.unwrap_or(0.5)),
        clearcoat: clearcoat.map_or(0.0, |c| unit(c.clearcoat_factor)),
        clearcoat_rough: clearcoat.map_or(0.0, |c| unit(c.clearcoat_roughness_factor)),
        transmission,
        mode: mode as u32,
        unlit: u32::from(more.unlit.is_some()),
        second,
        unused: [0; 2],
        maps,
    };
    let mut surface = Surface {
        // Glass that lets light through is drawn like any other see-through surface.
        mode: if transmission > 0.0 {
            Mode::Blend
        } else {
            mode
        },
        double_sided: material.double_sided,
        numbers: Numbers {
            mode: if transmission > 0.0 {
                Mode::Blend as u32
            } else {
                mode as u32
            },
            ..numbers
        },
        pictures,
    };
    lost.into_iter().for_each(|slot| surface.leave_out(slot));
    Ok(surface)
}

fn picture(glb: &Glb, info: &TextureInfo) -> Result<Picture> {
    let texture = get(&glb.json.textures, info.index, "texture")?;
    let image = texture
        .image()
        .ok_or_else(|| broken("a texture without an image"))?;
    let sampler = texture.sampler.and_then(|i| glb.json.samplers.get(i));
    let sampling = match sampler {
        Some(sampler) => {
            let wrap = |mode| match mode {
                Some(33071) => Wrap::Clamp,
                Some(33648) => Wrap::Mirror,
                _ => Wrap::Repeat,
            };
            Sampling {
                wrap: [wrap(sampler.wrap_s), wrap(sampler.wrap_t)],
                nearest: sampler.mag_filter == Some(9728),
            }
        }
        None => Sampling::default(),
    };
    let mut map = Map {
        set: info.tex_coord as usize,
        transform: Affine2::IDENTITY,
    };
    if let Some(transform) = &info.extensions.transform {
        map.set = transform.tex_coord.unwrap_or(info.tex_coord) as usize;
        let scale = transform.scale.unwrap_or([1.0; 2]).map(finite);
        let offset = transform.offset.unwrap_or_default().map(finite);
        // It turns the other way than usual, as V runs down.
        let angle = -finite(transform.rotation.unwrap_or(0.0));
        map.transform = Affine2::from_scale_angle_translation(scale.into(), angle, offset.into());
    }
    // There are two sets; Blender's exporter writes more only for a model that uses more.
    map.set = map.set.min(1);
    Ok(Picture {
        image,
        sampling,
        map,
    })
}

fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn unit(value: f32) -> f32 {
    finite(value).clamp(0.0, 1.0)
}
