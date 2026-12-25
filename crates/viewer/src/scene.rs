//! The meshes of the file as they stand in its scene: one list of triangles for each material, in Blender's axes, moved
//! and scaled into a ball of radius 1 around the middle of the model.

use std::collections::HashMap;
use std::ops::Range;

use bevy_mikktspace::{Geometry, TangentSpace, generate_tangents};
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Quat, Vec2, Vec3, Vec4};

use crate::error::{Error, Problem, Result, broken, too_large};
use crate::glb::{Glb, Node, Primitive, get};
use crate::material::{Mode, Surface};

const MOST_VERTICES: usize = 5_000_000;
const MOST_INDICES: usize = 30_000_000;
/// A see-through primitive is a part of its own, to be sorted; more than this are joined.
const MOST_PARTS: usize = 2000;
/// What makes the tangents recurses once for each triangle around a place, which ends the program when the stack is
/// full. Triangles around a place with more corners than this get none.
const MOST_AROUND: usize = 1000;
/// It also takes the square of that number for each place. Beyond the few, those squares are counted, up to this.
const FEW_AROUND: usize = 32;
const MOST_SQUARES: usize = 1 << 28;

/// What the model may still take.
struct Room {
    vertices: usize,
    indices: usize,
    /// For the squares of the corners around crowded places.
    squares: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    /// The last number is not used.
    normal: [i16; 4],
    /// The last number is the side of the bitangent.
    tangent: [i16; 4],
    uv: [[f32; 2]; 2],
    color: [u16; 4],
}

impl Vertex {
    pub fn normal(&self) -> Vec3 {
        let [x, y, z, _] = self.normal.map(f32::from);
        Vec3::new(x, y, z) / 32767.0
    }
}

/// A direction and a number from -1 to 1, as the graphics card reads them.
pub fn short(v: Vec3, w: f32) -> [i16; 4] {
    let v = v.normalize_or(Vec3::Z).extend(w);
    v.to_array().map(|v| (v * 32767.0) as i16)
}

/// Triangles that are drawn at once.
pub struct Part {
    pub material: usize,
    pub indices: Range<u32>,
    pub middle: Vec3,
}

pub struct Scene {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub parts: Vec<Part>,
    /// Of the bounding box, in the units of the file.
    pub middle: Vec3,
    pub size: Vec3,
    /// How many of these units became 1.
    pub radius: f32,
}

#[derive(Default)]
struct Pile {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

/// `stop` says whether nobody wants it any more.
pub fn build(glb: &Glb, surfaces: &[Surface], stop: &dyn Fn() -> bool) -> Result<Scene> {
    let mut piles: Vec<(usize, Pile)> = Vec::new();
    let mut places = HashMap::new();
    let (mut vertices, mut indices) = (0, 0);
    each(glb, surfaces, stop, |material, soup| {
        vertices += soup.positions.len();
        indices += soup.indices.len();
        let alone = surfaces[material].mode == Mode::Blend && piles.len() < MOST_PARTS;
        let place = if alone {
            piles.len()
        } else {
            *places.entry(material).or_insert(piles.len())
        };
        if place == piles.len() {
            piles.push((material, Pile::default()));
        }
        soup.pour(&mut piles[place].1);
    })?;
    join(piles, vertices, indices)
}

/// Only where the vertices stand, in Blender's axes and the units of the file.
pub fn points(glb: &Glb, surfaces: &[Surface], stop: &dyn Fn() -> bool) -> Result<Vec<Vec3>> {
    let mut points = Vec::new();
    each(glb, surfaces, stop, |_, soup| {
        points.extend(soup.positions);
    })?;
    if points.is_empty() {
        return Err(broken("nothing to show"));
    }
    Ok(points)
}

/// Every primitive of the scene with its material, where it stands.
fn each(
    glb: &Glb,
    surfaces: &[Surface],
    stop: &dyn Fn() -> bool,
    mut take: impl FnMut(usize, Soup),
) -> Result<()> {
    let worlds = worlds(&glb.json.nodes)?;
    let mut room = Room {
        vertices: MOST_VERTICES,
        indices: MOST_INDICES,
        squares: MOST_SQUARES,
    };
    for index in shown(glb)? {
        if stop() {
            return Err(broken("cancelled"));
        }
        let node = &glb.json.nodes[index];
        let Some(mesh) = node.mesh else {
            continue;
        };
        let mesh = get(&glb.json.meshes, mesh, "mesh")?;
        // The node and all primitives of its mesh, before any of them is looked at.
        glb.visit(1 + mesh.primitives.len())?;
        let weights = node.weights.as_ref().or(mesh.weights.as_ref());
        let joints = match node.skin {
            Some(skin) => joints(glb, skin, &worlds)?,
            None => Vec::new(),
        };
        for primitive in &mesh.primitives {
            if stop() {
                return Err(broken("cancelled"));
            }
            // The last surface is that of a primitive without a material.
            let material = primitive.material.unwrap_or(surfaces.len() - 1);
            let surface = get(surfaces, material, "material")?;
            let weights = weights.map_or(&[][..], Vec::as_slice);
            glb.visit(primitive.targets.len().min(weights.len()))?;
            let Some(mut soup) = Soup::read(glb, primitive, weights, surface, &mut room)? else {
                continue;
            };
            soup.place(worlds[index], &joints)?;
            // Its tangents may have made more vertices than were seen before it was read.
            let left = |room: usize, taken| room.checked_sub(taken);
            (room.vertices, room.indices) = left(room.vertices, soup.positions.len())
                .zip(left(room.indices, soup.indices.len()))
                .ok_or_else(|| too_large("its triangles"))?;
            take(material, soup);
        }
    }
    Ok(())
}

fn join(piles: Vec<(usize, Pile)>, vertices: usize, indices: usize) -> Result<Scene> {
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for vertex in piles.iter().flat_map(|(_, pile)| &pile.vertices) {
        low = low.min(vertex.position.into());
        high = high.max(vertex.position.into());
    }
    let (middle, size) = ((low + high) / 2.0, high - low);
    let radius = size.length() / 2.0;
    if indices == 0 || !(radius.is_finite() && radius > f32::MIN_POSITIVE) {
        return Err(broken("nothing to show"));
    }
    let mut scene = Scene {
        vertices: Vec::with_capacity(vertices),
        indices: Vec::with_capacity(indices),
        parts: Vec::with_capacity(piles.len()),
        middle,
        size,
        radius,
    };
    for (material, pile) in piles {
        let first = scene.vertices.len() as u32;
        let start = scene.indices.len() as u32;
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for mut vertex in pile.vertices {
            let position = (Vec3::from(vertex.position) - middle) / radius;
            (low, high) = (low.min(position), high.max(position));
            vertex.position = position.into();
            scene.vertices.push(vertex);
        }
        scene.indices.extend(pile.indices.iter().map(|i| first + i));
        scene.parts.push(Part {
            material,
            indices: start..scene.indices.len() as u32,
            middle: (low + high) / 2.0,
        });
    }
    Ok(scene)
}

/// Where each node stands, at rest.
fn worlds(nodes: &[Node]) -> Result<Vec<Mat4>> {
    let mut parents = vec![None; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        for &child in &node.children {
            let parent = parents
                .get_mut(child)
                .ok_or_else(|| broken("a child that is not there"))?;
            if parent.replace(index).is_some() {
                return Err(broken("a node with two parents"));
            }
        }
    }
    let mut worlds = vec![Mat4::IDENTITY; nodes.len()];
    let mut open: Vec<usize> = (0..nodes.len()).filter(|&i| parents[i].is_none()).collect();
    let mut seen = 0;
    while let Some(index) = open.pop() {
        seen += 1;
        let above = parents[index].map_or(Mat4::IDENTITY, |parent| worlds[parent]);
        worlds[index] = above * local(&nodes[index]);
        open.extend(&nodes[index].children);
    }
    // Nodes in a ring have no root, so they are never reached.
    if seen < nodes.len() {
        return Err(broken("nodes in a ring"));
    }
    Ok(worlds)
}

fn local(node: &Node) -> Mat4 {
    if let Some(matrix) = &node.matrix {
        return Mat4::from_cols_array(matrix);
    }
    let turn = Quat::from_array(node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]));
    let turn = if turn.length_squared() > 0.0 {
        turn.normalize()
    } else {
        Quat::IDENTITY
    };
    Mat4::from_scale_rotation_translation(
        node.scale.unwrap_or([1.0; 3]).into(),
        turn,
        node.translation.unwrap_or_default().into(),
    )
}

/// The nodes of the scene that is shown.
fn shown(glb: &Glb) -> Result<Vec<usize>> {
    let json = &glb.json;
    if json.scenes.is_empty() {
        return Ok((0..json.nodes.len()).collect());
    }
    let mut open = get(&json.scenes, json.scene.unwrap_or(0), "scene")?
        .nodes
        .clone();
    open.reverse();
    let mut found = Vec::new();
    let mut seen = vec![false; json.nodes.len()];
    while let Some(index) = open.pop() {
        let node = get(&json.nodes, index, "node")?;
        // `worlds` has shown that the nodes are trees, but the list of roots may name one twice.
        if std::mem::replace(&mut seen[index], true) {
            return Err(broken("a node that is twice in the scene"));
        }
        found.push(index);
        open.extend(node.children.iter().rev());
    }
    Ok(found)
}

fn joints(glb: &Glb, skin: usize, worlds: &[Mat4]) -> Result<Vec<Mat4>> {
    let skin = get(&glb.json.skins, skin, "skin")?;
    // Many nodes may share one skin, and each comes here.
    glb.allowed(skin.joints.len(), 16)?;
    let binds: Vec<[f32; 16]> = match skin.inverse_bind_matrices {
        Some(accessor) => glb.rows(accessor, 0.0)?,
        None => vec![Mat4::IDENTITY.to_cols_array(); skin.joints.len()],
    };
    if binds.len() < skin.joints.len() {
        return Err(broken("a skin without all its matrices"));
    }
    skin.joints
        .iter()
        .zip(&binds)
        .map(|(&joint, bind)| Ok(*get(worlds, joint, "joint")? * Mat4::from_cols_array(bind)))
        .collect()
}

/// One primitive, a list for each attribute.
struct Soup {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    /// Empty when no normal map needs them.
    tangents: Vec<Vec4>,
    uvs: [Vec<[f32; 2]>; 2],
    colors: Vec<[f32; 4]>,
    joints: Vec<[f32; 4]>,
    weights: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Soup {
    /// None for one without triangles.
    fn read(
        glb: &Glb,
        primitive: &Primitive,
        weights: &[f32],
        surface: &Surface,
        room: &mut Room,
    ) -> Result<Option<Self>> {
        let mode = primitive.mode.unwrap_or(4);
        let Some(position) = primitive.attributes.position.filter(|_| mode >= 4) else {
            return Ok(None);
        };
        let attributes = &primitive.attributes;
        // All sizes first, so that nothing is unpacked or made larger for a model that is too large.
        let count = glb.count(position)?;
        let corners = match primitive.indices {
            Some(accessor) => glb.count(accessor)?,
            None => count,
        };
        let corners = match mode {
            5 | 6 => corners.saturating_sub(2).saturating_mul(3),
            _ => corners / 3 * 3,
        };
        if count > room.vertices || corners > room.indices {
            return Err(too_large("its triangles"));
        }
        // An attribute has a row for each position, or none.
        let fits = |accessor| match glb.count(accessor)? {
            length if length == 0 || length == count => Ok(accessor),
            _ => Err(broken("attributes of different lengths")),
        };
        let mut positions = vectors(glb.rows(position, 0.0)?);
        let mut normals = match attributes.normal {
            Some(accessor) => vectors(glb.rows(fits(accessor)?, 0.0)?),
            None => Vec::new(),
        };
        for (target, &weight) in primitive.targets.iter().zip(weights) {
            if weight == 0.0 {
                continue;
            }
            for (accessor, list) in [
                (target.position, &mut positions),
                (target.normal, &mut normals),
            ] {
                if let Some(accessor) = accessor {
                    let moves = vectors(glb.rows(fits(accessor)?, 0.0)?);
                    for (value, by) in list.iter_mut().zip(moves) {
                        *value += by * weight;
                    }
                }
            }
        }
        let list = |accessor: Option<usize>, rest| match accessor {
            Some(accessor) => glb.rows::<4>(fits(accessor)?, rest),
            None => Ok(Vec::new()),
        };
        let uv = |accessor: Option<usize>| match accessor {
            Some(accessor) => glb.rows::<2>(fits(accessor)?, 0.0),
            None => Ok(Vec::new()),
        };
        let indices = match primitive.indices {
            Some(accessor) => glb.indices(accessor)?,
            None => (0..count as u32).collect(),
        };
        let mut soup = Self {
            positions,
            normals,
            tangents: list(attributes.tangent.filter(|_| surface.normal_map()), 1.0)?
                .into_iter()
                .map(Vec4::from)
                .collect(),
            uvs: [uv(attributes.uv0)?, uv(attributes.uv1)?],
            colors: list(attributes.color, 1.0)?,
            joints: list(attributes.joints, 0.0)?,
            weights: list(attributes.weights, 0.0)?,
            indices: triangles(mode, indices)?,
        };
        soup.check()?;
        if soup.indices.is_empty() {
            return Ok(None);
        }
        if soup.normals.is_empty() {
            soup.flatten(room.vertices)?;
        }
        if surface.normal_map() && soup.tangents.is_empty() {
            soup.find_tangents(surface, &mut room.squares);
        }
        Ok(Some(soup))
    }

    fn check(&self) -> Result<()> {
        let count = self.positions.len();
        if self.indices.iter().any(|&i| i as usize >= count) {
            return Err(broken("an index of a vertex that is not there"));
        }
        if !self.positions.iter().all(|p| p.is_finite()) {
            return Err(broken("a position that is no number"));
        }
        Ok(())
    }

    /// Without normals every triangle is flat, so each gets vertices of its own.
    fn flatten(&mut self, most: usize) -> Result<()> {
        if self.indices.len() > most {
            return Err(too_large("its flat triangles"));
        }
        let old = std::mem::take(&mut self.indices);
        self.keep(&old);
        self.tangents.clear();
        self.normals = self
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [(p[1] - p[0]).cross(p[2] - p[0]); 3])
            .collect();
        self.indices = (0..self.positions.len() as u32).collect();
        Ok(())
    }

    /// Makes the vertices anew from these old ones.
    fn keep(&mut self, old: &[u32]) {
        fn pick<T: Copy>(list: &mut Vec<T>, old: &[u32]) {
            if !list.is_empty() {
                *list = old.iter().map(|&i| list[i as usize]).collect();
            }
        }
        pick(&mut self.positions, old);
        pick(&mut self.normals, old);
        pick(&mut self.colors, old);
        pick(&mut self.joints, old);
        pick(&mut self.weights, old);
        self.uvs.iter_mut().for_each(|uv| pick(uv, old));
    }

    /// Tangents as MikkTSpace makes them, for which normal maps are baked.
    fn find_tangents(&mut self, surface: &Surface, squares: &mut usize) {
        let uvs: Vec<Vec2> = {
            let map = surface.normal_uv();
            let uvs = &self.uvs[map.set];
            if uvs.is_empty() {
                return;
            }
            uvs.iter().map(|&uv| map.apply(uv.into())).collect()
        };
        let faces = self.faces_for_tangents(squares);
        let mut corners = Corners {
            soup: self,
            faces,
            uvs,
            tangents: vec![[i16::MAX, 0, 0, i16::MAX]; self.indices.len()],
        };
        let Ok(()) = generate_tangents(&mut corners) else {
            return;
        };
        // Corners that share a vertex may differ in their tangent: each other tangent is another vertex.
        let tangents = corners.tangents;
        let mut old: Vec<u32> = (0..self.positions.len() as u32).collect();
        let mut firsts: Vec<Option<[i16; 4]>> = vec![None; old.len()];
        let mut others = HashMap::new();
        for (index, tangent) in self.indices.iter_mut().zip(tangents) {
            let first = firsts[*index as usize].get_or_insert(tangent);
            if *first != tangent {
                let vertex = *index;
                *index = *others.entry((vertex, tangent)).or_insert_with(|| {
                    old.push(vertex);
                    firsts.push(Some(tangent));
                    old.len() as u32 - 1
                });
            }
        }
        self.keep(&old);
        self.tangents = firsts
            .into_iter()
            .map(|t| Vec4::from(t.unwrap_or_default().map(|v| f32::from(v) / 32767.0)))
            .collect();
    }

    /// The triangles that get tangents. One without an area is left out: it is not seen, and it is looked for among all
    /// others. So is one at a place that too many triangles share.
    fn faces_for_tangents(&self, squares: &mut usize) -> Vec<u32> {
        // As they are compared there: by their value, so both zeros are the same.
        let place = |index: u32| (self.positions[index as usize] + Vec3::ZERO).to_array();
        let place = |index: u32| place(index).map(f32::to_bits);
        let triangles = self.indices.as_chunks::<3>().0;
        let has_area = |triangle: &[u32; 3]| {
            let [a, b, c] = triangle.map(place);
            a != b && b != c && c != a
        };
        let mut around: HashMap<[u32; 3], usize> = HashMap::new();
        for triangle in triangles.iter().filter(|t| has_area(t)) {
            for corner in triangle {
                *around.entry(place(*corner)).or_default() += 1;
            }
        }
        // In the order of the triangles, so that the same file always gets the same.
        for triangle in triangles.iter().filter(|t| has_area(t)) {
            for corner in triangle {
                let count = around.get_mut(&place(*corner));
                if let Some(count) =
                    count.filter(|count| (FEW_AROUND + 1..=MOST_AROUND).contains(*count))
                {
                    match squares.checked_sub(*count * *count) {
                        // Paid for: the mark keeps it from being counted again.
                        Some(left) => (*squares, *count) = (left, 0),
                        None => *count = usize::MAX,
                    }
                }
            }
        }
        let takes = |corner: &u32| around[&place(*corner)] <= MOST_AROUND;
        (0..)
            .zip(triangles)
            .filter(|(_, triangle)| has_area(triangle) && triangle.iter().all(takes))
            .map(|(face, _)| face)
            .collect()
    }

    /// Moves it to where it stands, in Blender's axes.
    fn place(&mut self, world: Mat4, joints: &[Mat4]) -> Result<()> {
        // glTF has Y up and the front at +Z.
        let axes = Mat4::from_cols(Vec4::X, Vec4::Z, Vec4::NEG_Y, Vec4::W);
        let skinned = !joints.is_empty() && !self.joints.is_empty() && !self.weights.is_empty();
        let mut turned = world.determinant() < 0.0;
        for index in 0..self.positions.len() {
            let matrix = if skinned {
                let mut sum = Mat4::ZERO;
                let weights = self.weights[index];
                let all: f32 = weights.iter().sum();
                for (joint, weight) in self.joints[index].into_iter().zip(weights) {
                    if weight != 0.0 {
                        sum += *get(joints, joint as usize, "joint")? * (weight / all);
                    }
                }
                sum
            } else {
                world
            };
            let matrix = axes * matrix;
            let linear = Mat3::from_mat4(matrix);
            let mirrored = linear.determinant() < 0.0;
            if skinned && index == 0 {
                turned = mirrored;
            }
            let position = matrix.transform_point3(self.positions[index]);
            if !position.is_finite() {
                return Err(broken("a position that is no number"));
            }
            self.positions[index] = position;
            // The inverse transpose up to its length, which a flat scale has too.
            let side = if mirrored { -1.0 } else { 1.0 };
            let [x, y, z] = [linear.x_axis, linear.y_axis, linear.z_axis];
            let across = Mat3::from_cols(y.cross(z), z.cross(x), x.cross(y));
            self.normals[index] = (across * self.normals[index]) * side;
            if let Some(tangent) = self.tangents.get_mut(index) {
                *tangent = (linear * tangent.truncate()).extend(tangent.w * side);
            }
        }
        if turned {
            for triangle in self.indices.as_chunks_mut::<3>().0 {
                triangle.swap(1, 2);
            }
        }
        Ok(())
    }

    fn pour(self, pile: &mut Pile) {
        let first = pile.vertices.len() as u32;
        pile.indices.extend(self.indices.iter().map(|i| first + i));
        pile.vertices.extend((0..self.positions.len()).map(|i| {
            let normal = self.normals[i];
            let tangent = self.tangents.get(i);
            // Without a normal map it is not used, but may not be zero.
            let tangent = tangent.map_or(Vec4::X, |t| *t);
            let uv = |set: usize| self.uvs[set].get(i).copied().unwrap_or_default();
            let color = self.colors.get(i).copied().unwrap_or([1.0; 4]);
            Vertex {
                position: self.positions[i].into(),
                normal: short(normal, 0.0),
                tangent: short(tangent.truncate(), if tangent.w < 0.0 { -1.0 } else { 1.0 }),
                uv: [uv(0), uv(1)],
                color: color.map(|c| (c.clamp(0.0, 1.0) * 65535.0) as u16),
            }
        }));
    }
}

fn vectors(rows: Vec<[f32; 3]>) -> Vec<Vec3> {
    rows.into_iter().map(Vec3::from).collect()
}

/// A list of triangles from a list, a strip or a fan.
fn triangles(mode: u32, mut indices: Vec<u32>) -> Result<Vec<u32>> {
    match mode {
        4 => {
            indices.truncate(indices.len() / 3 * 3);
            Ok(indices)
        }
        5 => Ok(indices
            .windows(3)
            .enumerate()
            .flat_map(|(i, t)| {
                if i % 2 == 0 {
                    [t[0], t[1], t[2]]
                } else {
                    [t[0], t[2], t[1]]
                }
            })
            .collect()),
        6 => Ok(indices
            .get(1..)
            .unwrap_or_default()
            .windows(2)
            .flat_map(|t| [indices[0], t[0], t[1]])
            .collect()),
        _ => Err(Error::new(
            Problem::Broken,
            "a primitive of an unknown kind",
        )),
    }
}

struct Corners<'a> {
    soup: &'a Soup,
    /// The triangles that are looked at.
    faces: Vec<u32>,
    uvs: Vec<Vec2>,
    /// For every corner of all triangles.
    tangents: Vec<[i16; 4]>,
}

impl Corners<'_> {
    fn at(&self, face: usize, corner: usize) -> usize {
        self.faces[face] as usize * 3 + corner
    }

    fn vertex(&self, face: usize, corner: usize) -> usize {
        self.soup.indices[self.at(face, corner)] as usize
    }
}

impl Geometry for Corners<'_> {
    fn num_faces(&self) -> usize {
        self.faces.len()
    }

    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }

    fn position(&self, face: usize, corner: usize) -> [f32; 3] {
        self.soup.positions[self.vertex(face, corner)].into()
    }

    fn normal(&self, face: usize, corner: usize) -> [f32; 3] {
        let normal = self.soup.normals[self.vertex(face, corner)];
        normal.normalize_or(Vec3::Z).into()
    }

    fn tex_coord(&self, face: usize, corner: usize) -> [f32; 2] {
        self.uvs[self.vertex(face, corner)].into()
    }

    fn set_tangent(&mut self, space: Option<TangentSpace>, face: usize, corner: usize) {
        if let Some(space) = space {
            let [x, y, z, side] = space.tangent_encoded();
            // V runs down in glTF, and up in a normal map.
            let at = self.at(face, corner);
            self.tangents[at] = [x, y, z, -side].map(|v| (v * 32767.0) as i16);
        }
    }
}
