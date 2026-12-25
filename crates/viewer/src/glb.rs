//! Reads the `.glb` container, its JSON and its numbers. Nothing in the file is trusted: every offset is checked, and
//! what is read in all has a limit, however often the file refers to the same bytes.

use std::cell::Cell;

use serde::Deserialize;

use crate::error::{Error, Problem, Result, broken, too_large};

/// All numbers that one file may give. A model of 2 million triangles has about 20 million.
const MOST_NUMBERS: usize = 100_000_000;
/// A visit of a node or of a primitive is charged as so many of them, so a file may ask for a million.
const VISIT: usize = 100;
const MOST_JSON: usize = 8 << 20;

/// What a file may require. Other extensions are ignored when they are optional.
const KNOWN: [&str; 4] = [
    "KHR_texture_transform",
    "KHR_mesh_quantization",
    "KHR_lights_punctual",
    "EXT_texture_webp",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
pub struct Json {
    pub scene: Option<usize>,
    pub scenes: Vec<Scene>,
    pub nodes: Vec<Node>,
    pub meshes: Vec<Mesh>,
    pub skins: Vec<Skin>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    pub images: Vec<Image>,
    pub samplers: Vec<Sampler>,
    extensions_required: Vec<String>,
    accessors: Vec<Accessor>,
    buffer_views: Vec<View>,
    buffers: Vec<Buffer>,
}

#[derive(Deserialize)]
pub struct Scene {
    #[serde(default)]
    pub nodes: Vec<usize>,
}

#[derive(Deserialize)]
pub struct Node {
    #[serde(default)]
    pub children: Vec<usize>,
    pub mesh: Option<usize>,
    pub skin: Option<usize>,
    pub matrix: Option<[f32; 16]>,
    pub translation: Option<[f32; 3]>,
    pub rotation: Option<[f32; 4]>,
    pub scale: Option<[f32; 3]>,
    pub weights: Option<Vec<f32>>,
}

#[derive(Deserialize)]
pub struct Mesh {
    pub primitives: Vec<Primitive>,
    pub weights: Option<Vec<f32>>,
}

#[derive(Deserialize)]
pub struct Primitive {
    pub attributes: Attributes,
    pub indices: Option<usize>,
    pub material: Option<usize>,
    pub mode: Option<u32>,
    #[serde(default)]
    pub targets: Vec<Target>,
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub struct Attributes {
    pub position: Option<usize>,
    pub normal: Option<usize>,
    pub tangent: Option<usize>,
    #[serde(rename = "TEXCOORD_0")]
    pub uv0: Option<usize>,
    #[serde(rename = "TEXCOORD_1")]
    pub uv1: Option<usize>,
    #[serde(rename = "COLOR_0")]
    pub color: Option<usize>,
    #[serde(rename = "JOINTS_0")]
    pub joints: Option<usize>,
    #[serde(rename = "WEIGHTS_0")]
    pub weights: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub struct Target {
    pub position: Option<usize>,
    pub normal: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skin {
    pub inverse_bind_matrices: Option<usize>,
    pub joints: Vec<usize>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Material {
    pub pbr_metallic_roughness: Pbr,
    pub normal_texture: Option<TextureInfo>,
    pub occlusion_texture: Option<TextureInfo>,
    pub emissive_texture: Option<TextureInfo>,
    pub emissive_factor: [f32; 3],
    pub alpha_mode: Option<String>,
    pub alpha_cutoff: Option<f32>,
    pub double_sided: bool,
    pub extensions: MaterialExtensions,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Pbr {
    pub base_color_factor: Option<[f32; 4]>,
    pub base_color_texture: Option<TextureInfo>,
    pub metallic_factor: Option<f32>,
    pub roughness_factor: Option<f32>,
    pub metallic_roughness_texture: Option<TextureInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextureInfo {
    pub index: usize,
    #[serde(default)]
    pub tex_coord: u32,
    /// Of a normal map.
    pub scale: Option<f32>,
    /// Of an occlusion map.
    pub strength: Option<f32>,
    #[serde(default)]
    pub extensions: TextureInfoExtensions,
}

#[derive(Deserialize, Default)]
pub struct TextureInfoExtensions {
    #[serde(rename = "KHR_texture_transform")]
    pub transform: Option<TextureTransform>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextureTransform {
    pub offset: Option<[f32; 2]>,
    pub rotation: Option<f32>,
    pub scale: Option<[f32; 2]>,
    pub tex_coord: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct MaterialExtensions {
    #[serde(rename = "KHR_materials_emissive_strength")]
    pub emissive_strength: Option<EmissiveStrength>,
    #[serde(rename = "KHR_materials_clearcoat")]
    pub clearcoat: Option<Clearcoat>,
    #[serde(rename = "KHR_materials_transmission")]
    pub transmission: Option<Transmission>,
    #[serde(rename = "KHR_materials_ior")]
    pub ior: Option<Ior>,
    #[serde(rename = "KHR_materials_specular")]
    pub specular: Option<Specular>,
    #[serde(rename = "KHR_materials_unlit")]
    pub unlit: Option<Unlit>,
}

#[derive(Deserialize)]
pub struct EmissiveStrength {
    #[serde(rename = "emissiveStrength")]
    pub strength: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clearcoat {
    #[serde(default)]
    pub clearcoat_factor: f32,
    #[serde(default)]
    pub clearcoat_roughness_factor: f32,
}

#[derive(Deserialize)]
pub struct Transmission {
    #[serde(rename = "transmissionFactor", default)]
    pub factor: f32,
}

#[derive(Deserialize)]
pub struct Ior {
    pub ior: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Specular {
    pub specular_factor: Option<f32>,
    pub specular_color_factor: Option<[f32; 3]>,
}

#[derive(Deserialize)]
pub struct Unlit {}

#[derive(Deserialize)]
pub struct Texture {
    source: Option<usize>,
    pub sampler: Option<usize>,
    #[serde(default)]
    extensions: TextureExtensions,
}

#[derive(Deserialize, Default)]
struct TextureExtensions {
    #[serde(rename = "EXT_texture_webp")]
    webp: Option<OtherSource>,
}

#[derive(Deserialize)]
struct OtherSource {
    source: Option<usize>,
}

impl Texture {
    pub fn image(&self) -> Option<usize> {
        let webp = self.extensions.webp.as_ref().and_then(|w| w.source);
        webp.or(self.source)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    uri: Option<String>,
    buffer_view: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sampler {
    pub mag_filter: Option<u32>,
    pub wrap_s: Option<u32>,
    pub wrap_t: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    #[serde(default)]
    normalized: bool,
    count: usize,
    #[serde(rename = "type")]
    shape: String,
    sparse: Option<Sparse>,
}

#[derive(Deserialize)]
struct Sparse {
    count: usize,
    indices: SparseIndices,
    values: SparseValues,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SparseIndices {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SparseValues {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

#[derive(Deserialize)]
struct Buffer {
    uri: Option<String>,
}

pub struct Glb<'a> {
    pub json: Json,
    binary: &'a [u8],
    numbers: Cell<usize>,
}

impl<'a> Glb<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self> {
        let word = |at: usize| {
            let four = bytes.get(at..at.checked_add(4)?)?;
            Some(u32::from_le_bytes(four.try_into().ok()?))
        };
        if bytes.get(..4) != Some(b"glTF") {
            return Err(broken("no glb header"));
        }
        if word(4) != Some(2) {
            return Err(broken("not version 2 of the format"));
        }
        let length = word(8).ok_or_else(|| broken("the header is cut"))? as usize;
        let whole = bytes
            .get(..length)
            .ok_or_else(|| broken("the file is shorter than its header says"))?;
        // A chunk is its length, its type and its data.
        let chunk = |at: usize| {
            let start = at.checked_add(8)?;
            let end = start.checked_add(word(at)? as usize)?;
            Some((word(at + 4)?, whole.get(start..end)?, end))
        };
        let Some((0x4E4F_534A, text, next)) = chunk(12) else {
            return Err(broken("no JSON chunk"));
        };
        if text.len() > MOST_JSON {
            return Err(too_large("the JSON chunk"));
        }
        let binary = match chunk(next) {
            Some((0x004E_4942, binary, _)) => binary,
            Some(_) => &[],
            None if next >= length => &[],
            None => return Err(broken("the binary chunk is cut")),
        };
        let json: Json = serde_json::from_slice(text).map_err(broken)?;
        let glb = Self {
            json,
            binary,
            numbers: Cell::new(MOST_NUMBERS),
        };
        glb.check()?;
        Ok(glb)
    }

    fn check(&self) -> Result<()> {
        let json = &self.json;
        // A picture in another file is only left out (`image`).
        if json.buffers.iter().any(|b| b.uri.is_some()) {
            return Err(Error::new(Problem::External, "a buffer has a uri"));
        }
        for name in &json.extensions_required {
            // A material extension that is not known leaves a plainer look, but the right model.
            // A texture of a format that is not known is left out.
            let look = name.starts_with("KHR_materials_") && !name.ends_with("SpecularGlossiness")
                || name == "KHR_texture_basisu";
            if !look && !KNOWN.contains(&name.as_str()) {
                return Err(Error::new(Problem::Unsupported, format!("it needs {name}")));
            }
        }
        Ok(())
    }

    fn view(&self, index: usize) -> Result<(&'a [u8], &View)> {
        let view = get(&self.json.buffer_views, index, "buffer view")?;
        if view.buffer != 0 {
            return Err(broken("a buffer that is not in the file"));
        }
        let bytes = cut(self.binary, view.byte_offset, view.byte_length)
            .ok_or_else(|| broken("a buffer view leads out of the file"))?;
        Ok((bytes, view))
    }

    /// The bytes of a picture as they are in the file.
    pub fn image(&self, index: usize) -> Result<&'a [u8]> {
        let image = get(&self.json.images, index, "image")?;
        // No other file is ever opened.
        if image.uri.is_some() {
            return Err(Error::new(Problem::External, "a picture has a uri"));
        }
        let view = image
            .buffer_view
            .ok_or_else(|| broken("an image without data"))?;
        Ok(self.view(view)?.0)
    }

    /// The rows of an accessor. One with fewer numbers in a row is filled up with `rest`, for a colour without alpha.
    pub fn rows<const N: usize>(&self, index: usize, rest: f32) -> Result<Vec<[f32; N]>> {
        let accessor = get(&self.json.accessors, index, "accessor")?;
        let has = width(&accessor.shape)?;
        if has > N || (has < N && (has, N) != (3, 4)) {
            return Err(broken("an accessor of another shape"));
        }
        let (kind, normal) = (accessor.component_type, accessor.normalized);
        let count = self.allowed(accessor.count, N)?;
        // Before anything is made of it: the view may not hold so much.
        let found = accessor
            .buffer_view
            .map(|view| self.elements(view, accessor.byte_offset, kind, has, count))
            .transpose()?;
        let mut rows = vec![[rest; N]; count];
        let fill = |row: &mut [f32; N], bytes: &[u8]| {
            for (value, bytes) in row.iter_mut().zip(bytes.chunks_exact(size(kind))) {
                *value = number(kind, normal, bytes);
            }
        };
        if let Some(found) = found {
            for (row, bytes) in rows.iter_mut().zip(found) {
                fill(row, bytes);
            }
        } else {
            rows.iter_mut().for_each(|row| row[..has].fill(0.0));
        }
        if let Some(sparse) = &accessor.sparse {
            let count = self.allowed(sparse.count, N)?;
            let (at, values) = (&sparse.indices, &sparse.values);
            if !matches!(at.component_type, 5121 | 5123 | 5125) {
                return Err(broken("sparse indices that are no whole numbers"));
            }
            let places =
                self.elements(at.buffer_view, at.byte_offset, at.component_type, 1, count)?;
            let values = self.elements(values.buffer_view, values.byte_offset, kind, has, count)?;
            for (place, bytes) in places.zip(values) {
                let row = rows.get_mut(whole(place) as usize);
                fill(row.ok_or_else(|| broken("a sparse index too high"))?, bytes);
            }
        }
        Ok(rows)
    }

    /// The indices of a primitive.
    pub fn indices(&self, index: usize) -> Result<Vec<u32>> {
        let accessor = get(&self.json.accessors, index, "accessor")?;
        let kind = accessor.component_type;
        if !matches!(kind, 5121 | 5123 | 5125) || accessor.shape != "SCALAR" {
            return Err(broken("indices that are no whole numbers"));
        }
        let (Some(view), None) = (accessor.buffer_view, &accessor.sparse) else {
            return Err(broken("indices without data"));
        };
        let count = self.allowed(accessor.count, 1)?;
        let found = self.elements(view, accessor.byte_offset, kind, 1, count)?;
        Ok(found.map(whole).collect())
    }

    /// How many rows an accessor says it has, to be checked before any of them is read.
    pub fn count(&self, index: usize) -> Result<usize> {
        Ok(get(&self.json.accessors, index, "accessor")?.count)
    }

    /// Counts what is about to be read, so that a small file cannot ask for endless memory.
    pub fn allowed(&self, count: usize, width: usize) -> Result<usize> {
        let left = count
            .checked_mul(width)
            .and_then(|n| self.numbers.get().checked_sub(n))
            .ok_or_else(|| too_large("the numbers in it"))?;
        self.numbers.set(left);
        Ok(count)
    }

    /// Charges visits of nodes and primitives: the same ones may be asked for over and over, and give nothing.
    pub fn visit(&self, count: usize) -> Result<()> {
        self.allowed(count, VISIT).map(drop)
    }

    fn elements(
        &self,
        view: usize,
        offset: usize,
        kind: u32,
        width: usize,
        count: usize,
    ) -> Result<impl Iterator<Item = &'a [u8]>> {
        let (bytes, view) = self.view(view)?;
        let length = size(kind) * width;
        if length == 0 {
            return Err(broken("numbers of an unknown type"));
        }
        let stride = view.byte_stride.unwrap_or(length);
        let end = count
            .checked_sub(1)
            .and_then(|last| last.checked_mul(stride))
            .and_then(|last| last.checked_add(length));
        let used = match end {
            _ if stride < length => None,
            None if count == 0 => Some(&[][..]),
            None => None,
            Some(end) => cut(bytes, offset, end),
        }
        .ok_or_else(|| broken("an accessor leads out of its buffer view"))?;
        Ok(used
            .chunks(stride)
            .map(move |bytes| &bytes[..length.min(bytes.len())]))
    }
}

pub fn get<'t, T>(list: &'t [T], index: usize, what: &str) -> Result<&'t T> {
    list.get(index)
        .ok_or_else(|| broken(format!("{what} {index} is not there")))
}

fn cut(bytes: &[u8], offset: usize, length: usize) -> Option<&[u8]> {
    bytes.get(offset..offset.checked_add(length)?)
}

fn width(shape: &str) -> Result<usize> {
    Ok(match shape {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => return Err(broken("an accessor of an unknown shape")),
    })
}

/// 0 for a type that does not exist.
fn size(kind: u32) -> usize {
    match kind {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => 0,
    }
}

fn number(kind: u32, normal: bool, bytes: &[u8]) -> f32 {
    let signed = |value: f32, most: f32| {
        if normal {
            (value / most).max(-1.0)
        } else {
            value
        }
    };
    match (kind, bytes) {
        (5120, &[a]) => signed(f32::from(a as i8), 127.0),
        (5122, &[a, b]) => signed(f32::from(i16::from_le_bytes([a, b])), 32767.0),
        (5126, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
        (5121, _) if normal => whole(bytes) as f32 / 255.0,
        (5123, _) if normal => whole(bytes) as f32 / 65535.0,
        _ => whole(bytes) as f32,
    }
}

fn whole(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .rev()
        .fold(0, |sum, byte| sum << 8 | u32::from(*byte))
}
