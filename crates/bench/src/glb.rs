//! Whether the viewer can show something of a `.glb`, told by its head and its JSON alone. The rules are those of
//! `crates/viewer` (`glb.rs`, `scene.rs`) that need no look at the numbers.

use std::io::{self, Read};

use serde::Deserialize;

/// As much as the viewer reads.
const MOST_JSON: u64 = 8 << 20;
/// What a file may require, as for the viewer.
const KNOWN: [&str; 5] = [
    "KHR_texture_transform",
    "KHR_mesh_quantization",
    "KHR_lights_punctual",
    "EXT_texture_webp",
    "KHR_texture_basisu",
];

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Json {
    scene: Option<usize>,
    scenes: Vec<Scene>,
    nodes: Vec<Node>,
    meshes: Vec<Mesh>,
    accessors: Vec<Accessor>,
    buffers: Vec<Buffer>,
    extensions_required: Vec<String>,
}

#[derive(Deserialize)]
struct Scene {
    #[serde(default)]
    nodes: Vec<usize>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(default)]
    children: Vec<usize>,
    mesh: Option<usize>,
}

#[derive(Deserialize)]
struct Mesh {
    primitives: Vec<Primitive>,
}

#[derive(Deserialize)]
struct Primitive {
    attributes: Attributes,
    indices: Option<usize>,
    mode: Option<u32>,
}

#[derive(Deserialize)]
struct Attributes {
    #[serde(rename = "POSITION")]
    position: Option<usize>,
}

#[derive(Deserialize)]
struct Accessor {
    count: usize,
}

#[derive(Deserialize)]
struct Buffer {
    uri: Option<String>,
}

/// Whether the file of `length` bytes that `from` reads is a whole GLB with something to draw. An error says that it
/// could not be read, not what it holds. `from` is dropped as soon as it is read: looking into the JSON takes a while.
pub fn can_show(mut from: impl Read, length: u64) -> io::Result<bool> {
    // The magic, the version and the length, then that of the JSON chunk and its type.
    let mut head = [0; 20];
    if length < head.len() as u64 {
        return Ok(false);
    }
    from.read_exact(&mut head)?;
    let word = |at: usize| u64::from(u32::from_le_bytes([0, 1, 2, 3].map(|i| head[at + i])));
    let (said, text) = (word(8), word(12));
    let after = (length - 20).checked_sub(text);
    let is_glb = head[..8] == *b"glTF\x02\0\0\0" && said == length && head[16..] == *b"JSON";
    let (true, Some(after)) = (is_glb && text <= MOST_JSON, after) else {
        return Ok(false);
    };
    let mut json = vec![0; text as usize];
    from.read_exact(&mut json)?;
    // The chunk after it, when there is one, is all there too.
    if after > 0 {
        let mut chunk = [0; 8];
        if after < 8 {
            return Ok(false);
        }
        from.read_exact(&mut chunk)?;
        if u64::from(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])) > after - 8 {
            return Ok(false);
        }
    }
    drop(from);
    Ok(serde_json::from_slice(&json).is_ok_and(|json| draws(&json).is_some()))
}

/// Some if the scene that is shown reaches triangles with positions.
fn draws(json: &Json) -> Option<()> {
    let known = |name: &String| {
        let look = name.starts_with("KHR_materials_") && !name.ends_with("SpecularGlossiness");
        look || KNOWN.contains(&name.as_str())
    };
    if json.buffers.iter().any(|b| b.uri.is_some()) || !json.extensions_required.iter().all(known) {
        return None;
    }
    let mut open = match json.scenes.is_empty() {
        true => (0..json.nodes.len()).collect(),
        false => json.scenes.get(json.scene.unwrap_or(0))?.nodes.clone(),
    };
    let is_triangles = |primitive: &Primitive| {
        let count = |accessor: usize| json.accessors.get(accessor).map(|a| a.count);
        let positions = primitive.attributes.position.and_then(count);
        let corners = match primitive.indices {
            Some(indices) => count(indices),
            None => positions,
        };
        matches!(primitive.mode.unwrap_or(4), 4..=6)
            && positions.is_some_and(|n| n > 0)
            && corners.is_some_and(|n| n >= 3)
    };
    let mut seen = vec![false; json.nodes.len()];
    // Many nodes may use one mesh.
    let mut looked = vec![false; json.meshes.len()];
    let mut found = false;
    while let Some(index) = open.pop() {
        let node = json.nodes.get(index)?;
        // Twice in the scene, or in a ring.
        if std::mem::replace(&mut seen[index], true) {
            return None;
        }
        // Unless the nodes are listed for want of a scene, its children are not reached otherwise.
        if !json.scenes.is_empty() {
            open.extend(&node.children);
        }
        if let Some(mesh) = node.mesh {
            let primitives = &json.meshes.get(mesh)?.primitives;
            if !std::mem::replace(&mut looked[mesh], true) {
                found |= primitives.iter().any(is_triangles);
            }
        }
    }
    found.then_some(())
}
