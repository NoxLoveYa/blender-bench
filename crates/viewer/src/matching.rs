//! Finds for every vertex of a model its place on another version of it, which shares no vertex and no name with it.
//!
//! Each model lies in its own ball of radius 1; `Fit` says how the ball of the old one lies in that of the new one.

use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec3A};

use crate::scene::{Vertex, short};

/// Vertices this near to each other are one point.
const WELD: f32 = 1e-4;
/// A finer model is matched by points that stand for all vertices around them.
const MOST_POINTS: usize = 40_000;
/// Triangles in a leaf of the tree.
const LEAF: usize = 4;
/// How much farther a place seems whose surface looks the other way, so that the inside does not go to the outside.
const TURNED: f32 = 1.5;
/// A piece with a longer diagonal is always matched, however far the other model is.
const LARGE: f32 = 1.4;
/// Pieces about as near to each other as this touch.
const TOUCH: f32 = 0.05;

/// How one ball lies in another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub middle: Vec3,
    pub radius: f32,
}

/// Where to look for the points of one ball in another. Not only as they lie there: when a model became wider or lower,
/// its lid should still find the lid.
#[derive(Clone, Copy)]
struct Stretch {
    middle: Vec3,
    size: Vec3,
}

impl Stretch {
    fn place(self, point: Vec3) -> Vec3 {
        self.middle + point * self.size
    }

    fn back(self) -> Self {
        Self {
            middle: -self.middle / self.size,
            size: 1.0 / self.size,
        }
    }
}

impl From<Fit> for Stretch {
    fn from(fit: Fit) -> Self {
        Self {
            middle: fit.middle,
            size: Vec3::splat(fit.radius),
        }
    }
}

/// Where a vertex is when its model has the shape of the other one, in the ball of its own model.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Mate {
    place: [f32; 3],
    /// The last number is 1 for a piece that has nothing like it in the other model: it grows out of one place.
    normal: [i16; 4],
}

/// The mates of the old and of the new model, and how the old one lies in the new one. None if there is no surface.
/// `placed` is how it lies by the coordinates of the files.
pub fn mates(
    old: (&[Vertex], &[u32]),
    new: (&[Vertex], &[u32]),
    placed: Fit,
) -> Option<([Vec<Mate>; 2], Fit)> {
    let (old, new) = (Shape::new(old.0, old.1), Shape::new(new.0, new.1));
    if old.triangles.is_empty() || new.triangles.is_empty() {
        return None;
    }
    let (old_tree, new_tree) = (Tree::new(&old), Tree::new(&new));
    let apart = |way: Stretch| {
        old.apart(&new_tree, way) + new.apart(&old_tree, way.back()) * way.size.element_sum() / 3.0
    };
    // The coordinates are best while the model grows by new parts. If it was scaled or moved, both stand on the same
    // floor, as large as their balls, as wide as each other, or stretched to the same box.
    let ((from, from_size), (to, to_size)) = (old.stand(), new.stand());
    let ratio = |new: f32, old: f32| (new / old.max(1e-3)).clamp(0.2, 5.0);
    let stood = |radius: f32| Fit {
        middle: to - from * radius,
        radius,
    };
    let wide = stood(ratio(
        to_size.truncate().length(),
        from_size.truncate().length(),
    ));
    let size = Vec3::from_array([0, 1, 2].map(|axis| ratio(to_size[axis], from_size[axis])));
    let boxes = Stretch {
        middle: to - from * size,
        size,
    };
    let mut best = (placed, Stretch::from(placed));
    let mut least = apart(best.1) / 1.25 - 0.01;
    for (fit, way) in [
        (stood(1.0), stood(1.0).into()),
        (wide, wide.into()),
        (stood(1.0), boxes),
    ] {
        let found = apart(way);
        if found < least {
            (best, least) = ((fit, way), found);
        }
    }
    let (fit, way) = best;
    let lies = Stretch::from(fit);
    let found = [
        old.mates(&new_tree, way, lies.back()),
        new.mates(&old_tree, way.back(), lies),
    ];
    Some((found, fit))
}

/// A model as points that are joined by triangles, near points next to each other.
struct Shape {
    points: Vec<Vec3>,
    normals: Vec<Vec3>,
    /// The point of each vertex.
    of: Vec<u32>,
    vertex_normals: Vec<Vec3>,
    /// By their vertices.
    triangles: Vec<[u32; 3]>,
}

impl Shape {
    fn new(vertices: &[Vertex], indices: &[u32]) -> Self {
        let places: Vec<Vec3> = vertices.iter().map(|v| v.position.into()).collect();
        let vertex_normals: Vec<Vec3> = vertices.iter().map(Vertex::normal).collect();
        let (mut of, mut count) = weld(&places, WELD);
        let mut cell = 0.01;
        while count > MOST_POINTS {
            (of, count) = weld(&places, cell);
            cell *= 1.5;
        }
        let mut points = vec![Vec3::ZERO; count];
        let mut normals = points.clone();
        let mut shares = vec![0.0f32; count];
        for ((&point, place), normal) in of.iter().zip(&places).zip(&vertex_normals) {
            points[point as usize] += *place;
            normals[point as usize] += *normal;
            shares[point as usize] += 1.0;
        }
        for (point, share) in points.iter_mut().zip(shares) {
            *point /= share;
        }
        for normal in &mut normals {
            *normal = normal.normalize_or_zero();
        }
        let point = |vertex: u32| of[vertex as usize];
        let mut triangles: Vec<[u32; 3]> = indices.as_chunks::<3>().0.to_vec();
        triangles.retain(|t| {
            let [a, b, c] = t.map(point);
            a != b && b != c && c != a
        });
        triangles.sort_unstable_by_key(|t| point(t[0]));
        Self {
            points,
            normals,
            of,
            vertex_normals,
            triangles,
        }
    }

    fn corners(&self, triangle: usize) -> [Vec3; 3] {
        self.triangles[triangle].map(|v| self.points[self.of[v as usize] as usize])
    }

    /// The middle of its floor, and its size.
    fn stand(&self) -> (Vec3, Vec3) {
        let low = self.points.iter().copied().fold(Vec3::INFINITY, Vec3::min);
        let high = self
            .points
            .iter()
            .copied()
            .fold(Vec3::NEG_INFINITY, Vec3::max);
        let middle = (low + high) / 2.0;
        (middle.with_z(low.z), high - low)
    }

    /// The mean way to the other model, from some of the points.
    fn apart(&self, other: &Tree, way: Stretch) -> f32 {
        let step = (self.points.len() / 400).max(1);
        let some = self.points.iter().zip(&self.normals).step_by(step);
        let ways = some.clone().map(|(&point, &normal)| {
            let at = way.place(point);
            other.nearest(at, normal, 0).place.distance(at)
        });
        ways.sum::<f32>() / some.len() as f32
    }

    /// `home` leads from the ball of the other model to the own one.
    fn mates(&self, other: &Tree, way: Stretch, home: Stretch) -> Vec<Mate> {
        let points: Vec<Vec3> = self.points.iter().map(|&point| way.place(point)).collect();
        let mut near = 0;
        let mut normals = Vec::with_capacity(points.len());
        let mut ways: Vec<Vec3> = Vec::with_capacity(points.len());
        for (&point, &normal) in points.iter().zip(&self.normals) {
            // The nearest triangle of the point before is a good first guess.
            let hit = other.nearest(point, normal, near);
            near = hit.triangle;
            normals.push(other.normal(&hit));
            ways.push(hit.place - point);
        }
        let edges = self.edges();
        let bases = bases(&points, &edges, &ways);
        calm(&points, &edges, &mut ways);
        self.of
            .iter()
            .zip(&self.vertex_normals)
            .map(|(&point, own)| {
                let point = point as usize;
                let (place, normal, alone) = match bases[point] {
                    Some(base) => (way.back().place(base), *own, 1.0),
                    None => (home.place(points[point] + ways[point]), normals[point], 0.0),
                };
                Mate {
                    place: place.into(),
                    normal: short(normal, alone),
                }
            })
            .collect()
    }

    fn edges(&self) -> Vec<[u32; 2]> {
        let mut edges: Vec<[u32; 2]> = self
            .triangles
            .iter()
            .flat_map(|t| {
                let [a, b, c] = t.map(|v| self.of[v as usize]);
                [
                    [a.min(b), a.max(b)],
                    [b.min(c), b.max(c)],
                    [c.min(a), c.max(a)],
                ]
            })
            .collect();
        edges.sort_unstable();
        edges.dedup();
        edges
    }
}

/// For the points of each piece that is far from all of the other model, for its size: the place where it sits,
/// which is where it comes nearest.
fn bases(points: &[Vec3], edges: &[[u32; 2]], ways: &[Vec3]) -> Vec<Option<Vec3>> {
    let mut parents: Vec<u32> = (0..points.len() as u32).collect();
    for &[a, b] in edges {
        let (a, b) = (root(&mut parents, a), root(&mut parents, b));
        parents[a.max(b) as usize] = a.min(b);
    }
    let far: Vec<bool> = pieces(points, &mut parents, ways)
        .iter()
        .map(|piece| {
            let size = piece.size();
            size < LARGE && piece.ways / piece.points > 0.03 + 0.15 * size
        })
        .collect();
    // Those that touch each other go as one: a handle does not fall into its screws.
    let (cells, count) = weld(points, TOUCH);
    let mut firsts = vec![None; count];
    for (point, &cell) in (0..).zip(&cells) {
        let own = root(&mut parents, point);
        if far[own as usize] {
            let first = root(&mut parents, *firsts[cell as usize].get_or_insert(own));
            parents[own.max(first) as usize] = own.min(first);
        }
    }
    let pieces = pieces(points, &mut parents, ways);
    (0..points.len() as u32)
        .map(|point| {
            let piece = root(&mut parents, point) as usize;
            far[piece].then(|| pieces[piece].base / pieces[piece].base_points)
        })
        .collect()
}

/// Each at the number of its root.
fn pieces(points: &[Vec3], parents: &mut [u32], ways: &[Vec3]) -> Vec<Piece> {
    let mut pieces = vec![Piece::default(); points.len()];
    let roots: Vec<usize> = (0..points.len() as u32)
        .map(|point| root(parents, point) as usize)
        .collect();
    for ((&piece, &point), way) in roots.iter().zip(points).zip(ways) {
        let piece = &mut pieces[piece];
        (piece.low, piece.high) = (piece.low.min(point), piece.high.max(point));
        piece.nearest = piece.nearest.min(way.length());
        piece.ways += way.length();
        piece.points += 1.0;
    }
    for ((&piece, &point), way) in roots.iter().zip(points).zip(ways) {
        let piece = &mut pieces[piece];
        if way.length() <= piece.nearest + 0.1 * piece.size() {
            piece.base += point;
            piece.base_points += 1.0;
        }
    }
    pieces
}
/// Points that are joined by triangles.
#[derive(Clone)]
struct Piece {
    low: Vec3,
    high: Vec3,
    points: f32,
    nearest: f32,
    ways: f32,
    base: Vec3,
    base_points: f32,
}

impl Default for Piece {
    fn default() -> Self {
        Self {
            low: Vec3::INFINITY,
            high: Vec3::NEG_INFINITY,
            points: 0.0,
            nearest: f32::INFINITY,
            ways: 0.0,
            base: Vec3::ZERO,
            base_points: 0.0,
        }
    }
}

impl Piece {
    fn size(&self) -> f32 {
        self.high.distance(self.low)
    }
}

fn root(parents: &mut [u32], mut point: u32) -> u32 {
    while parents[point as usize] != point {
        let above = parents[parents[point as usize] as usize];
        parents[point as usize] = above;
        point = above;
    }
    point
}

/// Neighbours whose nearest places are far from each other would pull the triangles between them across the model.
fn calm(points: &[Vec3], edges: &[[u32; 2]], ways: &mut [Vec3]) {
    let mut counts = vec![0.0f32; points.len()];
    for [a, b] in edges {
        counts[*a as usize] += 1.0;
        counts[*b as usize] += 1.0;
    }
    let mut sums = vec![Vec3::ZERO; points.len()];
    for _ in 0..12 {
        sums.fill(Vec3::ZERO);
        for [a, b] in edges {
            sums[*a as usize] += ways[*b as usize];
            sums[*b as usize] += ways[*a as usize];
        }
        for ((way, sum), count) in ways.iter_mut().zip(&sums).zip(&counts) {
            // Short ways stay as they are, so that there the two surfaces lie on each other.
            *way = way.lerp(*sum / count.max(1.0), (way.length() * 5.0).min(0.8));
        }
    }
    for _ in 0..24 {
        for &[a, b] in edges {
            let (a, b) = (a as usize, b as usize);
            let apart = ways[a] - ways[b];
            let (long, most) = (apart.length(), points[a].distance(points[b]) * 1.5 + 0.01);
            if long > most {
                let fix = apart * ((long - most) / long / 2.0);
                ways[a] -= fix;
                ways[b] += fix;
            }
        }
    }
}

/// The number of the cell of each place, and how many there are. Cells near each other have near numbers.
fn weld(places: &[Vec3], cell: f32) -> (Vec<u32>, usize) {
    let spread = |value: f32| {
        let mut bits = value as u64 & 0x1F_FFFF;
        for (shift, mask) in [
            (32, 0x001F_0000_0000_FFFF),
            (16, 0x001F_0000_FF00_00FF),
            (8, 0x100F_00F0_0F00_F00F),
            (4, 0x10C3_0C30_C30C_30C3),
            (2, 0x1249_2492_4924_9249),
        ] {
            bits = (bits | bits << shift) & mask;
        }
        bits
    };
    let mut keys: Vec<(u64, u32)> = places
        .iter()
        .zip(0..)
        .map(|(place, index)| {
            let at = (*place + 2.0) / cell;
            (spread(at.x) | spread(at.y) << 1 | spread(at.z) << 2, index)
        })
        .collect();
    keys.sort_unstable();
    let mut of = vec![0; places.len()];
    let mut count = 0;
    for (at, &(key, index)) in keys.iter().enumerate() {
        count += usize::from(at == 0 || keys[at - 1].0 != key);
        of[index as usize] = count as u32 - 1;
    }
    (of, count)
}

struct Hit {
    triangle: usize,
    /// The shares of its corners.
    shares: Vec3,
    place: Vec3,
    cost: f32,
}

/// The boxes around the triangles of a shape, which lie in the order of their place: box `i` holds `2i` and `2i + 1`.
struct Tree<'a> {
    shape: &'a Shape,
    boxes: Vec<(Vec3A, Vec3A)>,
    leaves: usize,
    facings: Vec<Vec3>,
}

impl<'a> Tree<'a> {
    fn new(shape: &'a Shape) -> Self {
        let count = shape.triangles.len();
        let leaves = count.div_ceil(LEAF).next_power_of_two();
        let mut boxes = vec![(Vec3A::INFINITY, Vec3A::NEG_INFINITY); leaves * 2];
        for triangle in 0..count {
            let (low, high) = &mut boxes[leaves + triangle / LEAF];
            for corner in shape.corners(triangle) {
                (*low, *high) = (low.min(corner.into()), high.max(corner.into()));
            }
        }
        for index in (1..leaves).rev() {
            let (a, b) = (boxes[index * 2], boxes[index * 2 + 1]);
            boxes[index] = (a.0.min(b.0), a.1.max(b.1));
        }
        let facings = shape
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|v| shape.vertex_normals[v as usize]);
                (a + b + c).normalize_or_zero()
            })
            .collect();
        Self {
            shape,
            boxes,
            leaves,
            facings,
        }
    }

    fn nearest(&self, at: Vec3, normal: Vec3, guess: usize) -> Hit {
        let mut best = self.hit(guess, at, normal);
        let point = Vec3A::from(at);
        let away = |index: usize| {
            let (low, high) = self.boxes[index];
            (low - point)
                .max(point - high)
                .max(Vec3A::ZERO)
                .length_squared()
        };
        let mut open = [1; 64];
        let mut count = 1;
        while count > 0 {
            count -= 1;
            let index = open[count];
            if away(index) >= best.cost {
                continue;
            }
            if index < self.leaves {
                let (a, b) = (index * 2, index * 2 + 1);
                let nearer_first = if away(a) < away(b) { [b, a] } else { [a, b] };
                open[count..count + 2].copy_from_slice(&nearer_first);
                count += 2;
                continue;
            }
            let first = (index - self.leaves) * LEAF;
            for triangle in first..(first + LEAF).min(self.facings.len()) {
                let hit = self.hit(triangle, at, normal);
                if hit.cost < best.cost {
                    best = hit;
                }
            }
        }
        best
    }

    fn hit(&self, triangle: usize, at: Vec3, normal: Vec3) -> Hit {
        let corners = self.shape.corners(triangle);
        let shares = closest(at, corners);
        let place = corners[0] * shares.x + corners[1] * shares.y + corners[2] * shares.z;
        let turned = 1.0 - normal.dot(self.facings[triangle]);
        let cost = place.distance_squared(at) * (1.0 + TURNED * turned);
        Hit {
            triangle,
            shares,
            place,
            // A triangle without an area gives no number.
            cost: if cost.is_finite() {
                cost
            } else {
                f32::INFINITY
            },
        }
    }

    fn normal(&self, hit: &Hit) -> Vec3 {
        let [a, b, c] =
            self.shape.triangles[hit.triangle].map(|v| self.shape.vertex_normals[v as usize]);
        a * hit.shares.x + b * hit.shares.y + c * hit.shares.z
    }
}

/// The point of a triangle that is nearest to `at`, as shares of its corners (Ericson, Real-Time Collision Detection).
fn closest(at: Vec3, [a, b, c]: [Vec3; 3]) -> Vec3 {
    let (ab, ac) = (b - a, c - a);
    let from = |corner: Vec3| (ab.dot(at - corner), ac.dot(at - corner));
    let ((d1, d2), (d3, d4), (d5, d6)) = (from(a), from(b), from(c));
    if d1 <= 0.0 && d2 <= 0.0 {
        return Vec3::X;
    }
    if d3 >= 0.0 && d4 <= d3 {
        return Vec3::Y;
    }
    if d6 >= 0.0 && d5 <= d6 {
        return Vec3::Z;
    }
    let (va, vb, vc) = (d3 * d6 - d5 * d4, d5 * d2 - d1 * d6, d1 * d4 - d3 * d2);
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let part = d1 / (d1 - d3);
        return Vec3::new(1.0 - part, part, 0.0);
    }
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let part = d2 / (d2 - d6);
        return Vec3::new(1.0 - part, 0.0, part);
    }
    if va <= 0.0 && d4 >= d3 && d5 >= d6 {
        let part = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return Vec3::new(0.0, 1.0 - part, part);
    }
    Vec3::new(va, vb, vc) / (va + vb + vc)
}
