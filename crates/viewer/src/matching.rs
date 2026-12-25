//! Finds for every vertex of a model its place on another version of it, which shares no vertex and no name with it.
//!
//! Each model lies in its own ball of radius 1; `Fit` says how the ball of the old one lies in that of the new one.

use std::cell::Cell;

use glam::{Vec3, Vec3A};

use crate::scene::Vertex;

/// Vertices this near to each other are one point.
const WELD: f32 = 1e-4;
/// Of a finer model only some points look for their place, and those around them go along.
const MOST_POINTS: usize = 30_000;
/// Triangles in a leaf of the tree.
const LEAF: usize = 4;
/// How much farther a place seems whose surface looks the other way, so that the inside does not go to the outside.
const TURNED: f32 = 1.5;
/// A shorter way cannot be seen: about one pixel of a large picture.
const STILL: f32 = 0.002;
/// A piece with a longer diagonal is always matched, however far the other model is.
const LARGE: f32 = 1.4;
/// A piece farther than this from the other model may have moved.
const MOVED: f32 = 0.01;
/// Pieces about as near to each other as this touch.
const TOUCH: f32 = 0.05;
/// Leaves of the tree that one match may look into. Where many triangles lie on each other, every search looks into
/// all of them, and that could take hours.
const MOST_LOOKS: usize = 1 << 28;

/// How one ball lies in another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub middle: Vec3,
    pub radius: f32,
}

impl Fit {
    pub const SAME: Self = Self {
        middle: Vec3::ZERO,
        radius: 1.0,
    };

    pub fn place(self, point: Vec3) -> Vec3 {
        self.middle + point * self.radius
    }

    /// On the way to another.
    pub fn towards(self, to: Self, part: f32) -> Self {
        Self {
            middle: self.middle.lerp(to.middle, part),
            radius: self.radius + (to.radius - self.radius) * part,
        }
    }

    /// The least that holds both.
    pub fn around(self, other: Self) -> Self {
        let apart = other.middle - self.middle;
        let far = apart.length();
        if far + other.radius <= self.radius {
            return self;
        }
        if far + self.radius <= other.radius {
            return other;
        }
        let radius = (far + self.radius + other.radius) / 2.0;
        Self {
            middle: self.middle + apart * ((radius - self.radius) / far),
            radius,
        }
    }

    /// This one inside another.
    pub fn within(self, outer: Self) -> Self {
        Self {
            middle: outer.place(self.middle),
            radius: self.radius * outer.radius,
        }
    }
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

/// The way of a vertex to its place in the other version, by lengths in the ball of its own.
#[derive(Clone, Copy)]
pub struct Way {
    pub shift: Vec3,
    /// Of the surface there.
    pub normal: Vec3,
    /// It belongs to a piece that has nothing like it in the other version, and leads to where that would sit.
    pub alone: bool,
    /// The corners of the triangle there, and their shares.
    pub at: [u32; 3],
    pub shares: Vec3,
}

impl Way {
    pub fn is_still(&self) -> bool {
        self.shift == Vec3::ZERO && !self.alone
    }
}

pub struct Match {
    /// For each vertex of the old model, and of the new one.
    pub ways: [Vec<Way>; 2],
    /// How the old one lies in the ball of the new one.
    pub fit: Fit,
}

impl Match {
    /// None if there is no surface, or too much lies on each other to search it. `placed` is how the old one lies by
    /// the coordinates of the files.
    pub fn new(old: (&[Vertex], &[u32]), new: (&[Vertex], &[u32]), placed: Fit) -> Option<Self> {
        let (old, new) = (Shape::new(old.0, old.1), Shape::new(new.0, new.1));
        if old.triangles.is_empty() || new.triangles.is_empty() {
            return None;
        }
        let looks = Cell::new(MOST_LOOKS);
        let (mut old_tree, mut new_tree) = (Tree::new(&old, &looks), Tree::new(&new, &looks));
        let apart = |way: Stretch| {
            old.apart(&new_tree, way)
                + new.apart(&old_tree, way.back()) * way.size.element_sum() / 3.0
        };
        // The coordinates are best while the model grows by new parts. If it was scaled or moved, both stand on the
        // same floor, as large as their balls, as wide as each other, or stretched to the same box.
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
            if least <= 0.0 {
                break;
            }
            let found = apart(way);
            if found < least {
                (best, least) = ((fit, way), found);
            }
        }
        let (fit, way) = best;
        let lies = Stretch::from(fit);
        let (olds, news) = (old.look(&new_tree, way), new.look(&old_tree, way.back()));
        // Nothing turns into a piece that comes or goes by itself.
        old_tree.leave_out(&olds.seats);
        new_tree.leave_out(&news.seats);
        let ways = [
            old.ways(olds, &new_tree, way, lies.back()),
            new.ways(news, &old_tree, way.back(), lies),
        ];
        // What was found after the last look is of no use.
        (looks.get() > 0).then_some(Self { ways, fit })
    }
}

/// A model with the points that look for their place, near points next to each other.
struct Shape {
    places: Vec<Vec3>,
    normals: Vec<Vec3>,
    /// By their vertices, near ones next to each other.
    triangles: Vec<[u32; 3]>,
    /// The vertex that stands for each point, and the point of each vertex.
    points: Vec<u32>,
    of: Vec<u32>,
}

impl Shape {
    fn new(vertices: &[Vertex], indices: &[u32]) -> Self {
        let places: Vec<Vec3> = vertices.iter().map(|v| v.position.into()).collect();
        let normals: Vec<Vec3> = vertices.iter().map(Vertex::normal).collect();
        let (mut of, mut points) = weld(&places, WELD);
        let mut triangles: Vec<[u32; 3]> = indices.as_chunks::<3>().0.to_vec();
        triangles.retain(|t| {
            let [a, b, c] = t.map(|v| of[v as usize]);
            a != b && b != c && c != a
        });
        triangles.sort_unstable_by_key(|t| of[t[0] as usize]);
        let mut cell = 0.008;
        while points.len() > MOST_POINTS {
            (of, points) = weld(&places, cell);
            cell *= 1.4;
        }
        Self {
            places,
            normals,
            triangles,
            points,
            of,
        }
    }

    fn corners(&self, triangle: usize) -> [Vec3; 3] {
        self.triangles[triangle].map(|v| self.places[v as usize])
    }

    /// The place and the normal of each point.
    fn points(&self) -> impl ExactSizeIterator<Item = (Vec3, Vec3)> {
        self.points
            .iter()
            .map(|&v| (self.places[v as usize], self.normals[v as usize]))
    }

    /// The middle of its floor, and its size.
    fn stand(&self) -> (Vec3, Vec3) {
        let low = self.places.iter().copied().fold(Vec3::INFINITY, Vec3::min);
        let high = self
            .places
            .iter()
            .copied()
            .fold(Vec3::NEG_INFINITY, Vec3::max);
        let middle = (low + high) / 2.0;
        (middle.with_z(low.z), high - low)
    }

    /// The mean way to the other model, from some of the points.
    fn apart(&self, other: &Tree, way: Stretch) -> f32 {
        let some = self.points().step_by((self.points.len() / 400).max(1));
        let count = some.len() as f32;
        let ways = some.map(|(point, normal)| {
            let at = way.place(point);
            other.nearest(at, normal, 0).place.distance(at)
        });
        ways.sum::<f32>() / count
    }

    fn look(&self, other: &Tree, way: Stretch) -> Found {
        let points: Vec<Vec3> = self.points().map(|(point, _)| way.place(point)).collect();
        let mut near = 0;
        let mut hits = Vec::with_capacity(points.len());
        let mut ways: Vec<Vec3> = Vec::with_capacity(points.len());
        for (&point, (_, normal)) in points.iter().zip(self.points()) {
            // The nearest triangle of the point before is a good first guess.
            let hit = other.nearest(point, normal, near);
            near = hit.triangle;
            let way = hit.place - point;
            ways.push(if way.length() < STILL {
                Vec3::ZERO
            } else {
                way
            });
            hits.push(hit);
        }
        let edges = self.edges();
        let mut parents: Vec<u32> = (0..points.len() as u32).collect();
        for &[a, b] in &edges {
            join(&mut parents, a, b);
        }
        let alone = self.drift(other, &points, &mut parents, &mut hits, &mut ways);
        Found {
            seats: seats(&points, &mut parents, &ways, &alone),
            points,
            edges,
            hits,
            ways,
        }
    }

    /// Where a small piece moved, its points do not lie next to their own places in the other model, but all of it does
    /// after the same shift. Says which pieces have nothing like them there, each at the number of its root.
    fn drift(
        &self,
        other: &Tree,
        points: &[Vec3],
        parents: &mut [u32],
        hits: &mut [Hit],
        ways: &mut [Vec3],
    ) -> Vec<bool> {
        let mut alone = vec![false; points.len()];
        let pieces = pieces(points, parents, ways);
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
        for point in 0..points.len() {
            let piece = root(parents, point as u32) as usize;
            if pieces[piece].size() < LARGE && pieces[piece].mean() > MOVED {
                members[piece].push(point);
            }
        }
        let normal = |point: usize| self.normals[self.points[point] as usize];
        for ((piece, members), alone) in pieces.iter().zip(members).zip(&mut alone) {
            if members.is_empty() {
                continue;
            }
            let some = || members.iter().step_by(members.len().div_ceil(80));
            let count = some().count() as f32;
            let (mut shift, mut near) = (Vec3::ZERO, hits[members[0]].triangle);
            let mut left = 0.0;
            for _ in 0..12 {
                let mut step = Vec3::ZERO;
                left = 0.0;
                for &point in some() {
                    let at = points[point] + shift;
                    let hit = other.nearest(at, normal(point), near);
                    near = hit.triangle;
                    step += (hit.place - at) / count;
                    left += hit.place.distance(at) / count;
                }
                if step.length() < STILL / 2.0 {
                    break;
                }
                shift += step;
            }
            let (size, mean) = (piece.size(), piece.mean());
            let is_like = left < mean * 0.5 && shift.length() < size;
            // What is far away should fit well: a handle that is new also comes to rest on a lid, but badly.
            *alone = if is_like {
                left > mean * 0.1 && mean > 0.03 + 0.15 * size
            } else {
                mean > 0.02 + 0.05 * size
            };
            if *alone || !is_like {
                continue;
            }
            for point in members {
                let hit = other.nearest(points[point] + shift, normal(point), near);
                near = hit.triangle;
                ways[point] = hit.place - points[point];
                hits[point] = hit;
            }
        }
        alone
    }

    /// `home` leads from the ball of the other model to the own one.
    fn ways(&self, found: Found, other: &Tree, way: Stretch, home: Stretch) -> Vec<Way> {
        let Found {
            points,
            edges,
            mut hits,
            mut ways,
            seats,
        } = found;
        for (index, (_, normal)) in self.points().enumerate() {
            let hit = &mut hits[index];
            if seats[index].is_none() && other.left_out[hit.triangle] {
                *hit = other.nearest(points[index], normal, hit.triangle);
                ways[index] = hit.place - points[index];
            }
        }
        calm(&points, &edges, &mut ways);
        self.of
            .iter()
            .zip(&self.places)
            .zip(&self.normals)
            .map(|((&point, &place), &own)| {
                let mut point = point as usize;
                let seat = seats[point];
                if let Some(Seat::Along(other)) = seat {
                    point = other as usize;
                }
                let hit = &hits[point];
                let (at, shares) = (other.shape.triangles[hit.triangle], hit.shares);
                let (shift, normal, alone) = match seat {
                    Some(Seat::Base(base)) => (way.back().place(base) - place, own, true),
                    _ => {
                        // What lies around the point goes the same way.
                        let shift = home.place(way.place(place) + ways[point]) - place;
                        if shift.length() < STILL {
                            (Vec3::ZERO, own, false)
                        } else {
                            // Beyond an edge it would only make a bright seam.
                            let there = other.normal(hit);
                            let is_like = there.dot(own) > 0.7;
                            (shift, if is_like { there } else { own }, false)
                        }
                    }
                };
                Way {
                    shift,
                    normal,
                    alone,
                    at,
                    shares,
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
            .filter(|[a, b]| a != b)
            .collect();
        edges.sort_unstable();
        edges.dedup();
        edges
    }
}

/// Where a point of a piece goes that has nothing like it in the other model.
#[derive(Clone, Copy)]
enum Seat {
    /// The place there where the piece would sit.
    Base(Vec3),
    /// With this point, which it touches: a screw stays in its handle.
    Along(u32),
}

/// What the points of a shape found in another one.
struct Found {
    points: Vec<Vec3>,
    edges: Vec<[u32; 2]>,
    hits: Vec<Hit>,
    ways: Vec<Vec3>,
    seats: Vec<Option<Seat>>,
}

/// For the points of each piece that has nothing like it in the other model. It would sit next to where it comes nearest.
/// Nothing flies to a far place: then it goes with what it touches, or stays where it is.
fn seats(points: &[Vec3], parents: &mut [u32], ways: &[Vec3], alone: &[bool]) -> Vec<Option<Seat>> {
    // Those that touch each other go as one, unless each has its own hold: a handle does not fall into its screws.
    let holds: Vec<bool> = pieces(points, parents, ways)
        .iter()
        .map(|piece| piece.nearest < TOUCH / 2.0)
        .collect();
    let (cells, firsts) = weld(points, TOUCH);
    let mut firsts = vec![None; firsts.len()];
    for (point, &cell) in (0..).zip(&cells) {
        let own = root(parents, point);
        if alone[own as usize] {
            let first = *firsts[cell as usize].get_or_insert(own);
            if !holds[own as usize] || !holds[root(parents, first) as usize] {
                join(parents, own, first);
            }
        }
    }
    let roots: Vec<usize> = (0..points.len() as u32)
        .map(|point| root(parents, point) as usize)
        .collect();
    let seats: Vec<Option<Seat>> = pieces(points, parents, ways)
        .iter()
        .zip(alone)
        .map(|(piece, &is_alone)| {
            if !is_alone {
                return None;
            }
            let (middle, size) = ((piece.low + piece.high) / 2.0, piece.size());
            if piece.nearest <= size * 0.3 {
                return Some(Seat::Base(piece.base / piece.base_points));
            }
            let others = (0..).zip(points.iter().zip(&roots));
            let nearest = others
                .filter(|(_, (_, root))| !alone[**root])
                .map(|(point, (place, _))| (point, place.distance(middle)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            Some(match nearest {
                Some((point, far)) if far < size / 2.0 + TOUCH => Seat::Along(point),
                _ => Seat::Base(middle),
            })
        })
        .collect();
    roots.iter().map(|&piece| seats[piece]).collect()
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
            piece.base += point + *way;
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

    /// How far its points are from the other model.
    fn mean(&self) -> f32 {
        self.ways / self.points
    }
}

fn join(parents: &mut [u32], a: u32, b: u32) {
    let (a, b) = (root(parents, a), root(parents, b));
    parents[a.max(b) as usize] = a.min(b);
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
/// Pieces that stand still stay so.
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

/// The number of the cell of each place, and the first place in each cell. Cells near each other have near numbers.
fn weld(places: &[Vec3], cell: f32) -> (Vec<u32>, Vec<u32>) {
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
            let at = (*place + 8.0) / cell;
            (spread(at.x) | spread(at.y) << 1 | spread(at.z) << 2, index)
        })
        .collect();
    keys.sort_unstable();
    let mut of = vec![0; places.len()];
    let mut firsts = Vec::new();
    for (at, &(key, index)) in keys.iter().enumerate() {
        if at == 0 || keys[at - 1].0 != key {
            firsts.push(index);
        }
        of[index as usize] = firsts.len() as u32 - 1;
    }
    (of, firsts)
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
    /// The triangles that are not found.
    left_out: Vec<bool>,
    /// What is left of `MOST_LOOKS`.
    looks: &'a Cell<usize>,
}

impl<'a> Tree<'a> {
    fn new(shape: &'a Shape, looks: &'a Cell<usize>) -> Self {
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
                let [a, b, c] = t.map(|v| shape.normals[v as usize]);
                (a + b + c).normalize_or_zero()
            })
            .collect();
        Self {
            shape,
            boxes,
            leaves,
            facings,
            left_out: vec![false; count],
            looks,
        }
    }

    /// The pieces whose points have a seat.
    fn leave_out(&mut self, seats: &[Option<Seat>]) {
        for (out, [corner, ..]) in self.left_out.iter_mut().zip(&self.shape.triangles) {
            *out = seats[self.shape.of[*corner as usize] as usize].is_some();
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
                let nearer_last = if away(a) < away(b) { [b, a] } else { [a, b] };
                open[count..count + 2].copy_from_slice(&nearer_last);
                count += 2;
                continue;
            }
            let Some(left) = self.looks.get().checked_sub(1) else {
                break;
            };
            self.looks.set(left);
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
            cost: if cost.is_finite() && !self.left_out[triangle] {
                cost
            } else {
                f32::INFINITY
            },
        }
    }

    fn normal(&self, hit: &Hit) -> Vec3 {
        let [a, b, c] = self.shape.triangles[hit.triangle].map(|v| self.shape.normals[v as usize]);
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
